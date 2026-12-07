"""A running client: connection, world models and a 20 tps tick loop.

Everything inbound goes through :meth:`Bot._handle`, which updates the models
and then hands the packet to waiters and event listeners.  Because this pump is
the only reader of the connection queue, :class:`PlayerController` waits for
packets through :attr:`Bot.wait` instead of pulling from the socket itself.

    bot = Bot("play.example.org", 25565, "Agent")
    await bot.connect()
    await bot.start()
    await bot.player.walk("forward")
    await bot.stop()
"""

from __future__ import annotations

import asyncio
import logging
import time
from collections import deque
from typing import Any, Callable, Iterable

from .entities import EntityManager
from .events import EventBus
from .net import login
from .net.connection import Connection, Packet
from .player.controller import PlayerController
from .player.inventory import Inventory
from .protocol.schema import load_schema
from .world.blocks import blocks as load_blocks
from .world.items import items as load_items
from .world.world import World

log = logging.getLogger("mcagent.bot")

TPS = 20

#: how long to sit dead before asking the server to respawn us
RESPAWN_DELAY = 1.5

#: clientbound packets that only matter for rendering; acknowledged, not stored
IGNORED = frozenset({
    "animation", "sound_effect", "entity_sound_effect", "stop_sound", "world_particles",
    "world_event", "entity_effect", "remove_entity_effect", "damage_event", "hurt_animation",
    "set_projectile_power", "face_player", "boss_bar", "world_border_center",
    "world_border_size", "world_border_lerp_size", "world_border_warning_delay",
    "world_border_warning_reach", "initialize_world_border", "set_ticking_state",
    "step_tick", "bundle_delimiter", "debug_sample", "custom_report_details",
    "playerlist_header", "set_title_text", "set_title_subtitle", "set_title_time",
    "clear_titles", "open_book", "open_sign_entity", "hide_message", "camera",
    "server_links", "store_cookie", "cookie_request", "transfer", "server_data",
    "statistics", "teams", "scoreboard_objective", "scoreboard_display_objective",
    "scoreboard_score", "reset_score", "select_advancement_tab", "advancements",
    "unlock_recipes", "set_cooldown", "explosion", "map", "tile_entity_data",
    "block_action", "kick_disconnect", "chunk_batch_start", "chunk_batch_finished",
    "remove_resource_pack", "add_resource_pack", "update_view_distance",
    "simulation_distance",
})


class _Waiter:
    __slots__ = ("names", "future")

    def __init__(self, names: Iterable[str]):
        self.names = frozenset(names)
        self.future = asyncio.get_running_loop().create_future()


class Bot:
    def __init__(self, host: str = "127.0.0.1", port: int = 25565, username: str = "Agent",
                 *, version: str = "1.21.1", overrides: str | dict | None = None,
                 chat_limit: int = 200, auto_respawn: bool = True, tick: bool = True):
        schema = load_schema(version, overrides_path=overrides)
        self.registry_blocks = load_blocks(version)
        self.registry_items = load_items(version)
        self.world = World(self.registry_blocks)
        self.entities = EntityManager()
        self.inventory = Inventory(self.registry_items)
        self.conn = Connection(schema, host, port)
        self.conn.on_registry = self.world.registries.add_registry_data
        self.player = PlayerController(self.conn, world=self.world, entities=self.entities,
                                       inventory=self.inventory, items=self.registry_items,
                                       name=username)
        #: the controller asks for packets here rather than eating the queue
        self.player.waiter = self.wait

        self.username = username
        self.version = version
        self.auto_respawn = auto_respawn
        self.tick_enabled = tick
        self.events = EventBus()
        self.chat: deque[dict] = deque(maxlen=chat_limit)
        self.recipes: dict[str, list] = {}
        self.time_of_day: int | None = None
        self.world_age: int | None = None
        self.connected = False
        self.started = False
        self.login_result: login.LoginResult | None = None
        self.errors: list[str] = []
        self.packets_seen: dict[str, int] = {}
        self._waiters: list[_Waiter] = []
        self._tasks: list[asyncio.Task] = []
        self._last_keep_alive = time.time()
        self._dead_since: float | None = None
        self._on_listeners: list[Callable] = []

    # ------------------------------------------------------------------
    # lifecycle
    # ------------------------------------------------------------------
    async def connect(self, *, locale: str = "en_us", view_distance: int = 12,
                      timeout: float = 30.0) -> "Bot":
        """Handshake, login, configuration, and the first play packet."""
        await self.conn.connect(timeout=min(15.0, timeout))
        await login.authenticate(self.conn, self.username, timeout=timeout)
        self.login_result = await login.complete_configuration(
            self.conn, locale=locale, view_distance=view_distance, timeout=timeout)
        spawn = await login.enter_play(self.conn, timeout=timeout)
        self._on_login(spawn)
        self.connected = True
        return self

    async def start(self) -> "Bot":
        if self.started:
            return self
        self.started = True
        self._tasks.append(asyncio.create_task(self._pump(), name="mc-pump"))
        if self.tick_enabled:
            self._tasks.append(asyncio.create_task(self._loop(), name="mc-tick"))
        return self

    async def stop(self) -> None:
        self.started = False
        for task in self._tasks:
            task.cancel()
        for task in self._tasks:
            try:
                await task
            except (asyncio.CancelledError, Exception):  # noqa: BLE001 - shutdown
                pass
        self._tasks.clear()
        for waiter in self._waiters:
            if not waiter.future.done():
                waiter.future.cancel()
        self._waiters.clear()
        await self.conn.close()
        self.connected = False

    async def __aenter__(self) -> "Bot":
        await self.connect()
        return await self.start()

    async def __aexit__(self, *exc) -> None:
        await self.stop()

    def on(self, event: str, handler: Callable) -> Callable:
        """Listen for ``"packet"``, ``"<packet name>"``, ``"chat"``, ``"move"``..."""
        self.events.on(event, handler)
        return handler

    # ------------------------------------------------------------------
    # waiting
    # ------------------------------------------------------------------
    async def wait(self, *names: str, timeout: float = 5.0) -> Packet:
        waiter = _Waiter(names)
        self._waiters.append(waiter)
        try:
            return await asyncio.wait_for(waiter.future, timeout=timeout)
        except asyncio.TimeoutError:
            raise TimeoutError(f"no {names} within {timeout}s") from None
        finally:
            if waiter in self._waiters:
                self._waiters.remove(waiter)

    async def wait_until(self, predicate: Callable[[], bool], *, timeout: float = 10.0,
                         every: float = 0.05) -> bool:
        """Poll a model condition, e.g. "the block at X is gone"."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if predicate():
                return True
            await asyncio.sleep(every)
        return bool(predicate())

    def _resolve_waiters(self, pkt: Packet) -> None:
        for waiter in list(self._waiters):
            if pkt.name in waiter.names and not waiter.future.done():
                self._waiters.remove(waiter)
                waiter.future.set_result(pkt)

    # ------------------------------------------------------------------
    # the receive pump
    # ------------------------------------------------------------------
    async def _pump(self) -> None:
        while not self.conn.closed:
            try:
                pkt = await self.conn.recv(timeout=0.5)
            except asyncio.TimeoutError:
                continue
            except Exception as exc:  # noqa: BLE001 - defensive
                self.errors.append(f"recv: {type(exc).__name__}: {exc}")
                return
            try:
                await self._handle(pkt)
            except Exception as exc:  # noqa: BLE001 - one bad packet is not fatal
                self.errors.append(f"{pkt.name}: {type(exc).__name__}: {exc}")
                log.exception("handler failed for %s", pkt.name)
        self.connected = False
        self.events.emit("disconnect", self.conn.close_reason)

    async def _handle(self, pkt: Packet) -> None:  # noqa: C901 - one flat dispatch
        name = pkt.name
        self.packets_seen[name] = self.packets_seen.get(name, 0) + 1
        data = pkt.data
        send = self.conn.send

        if name == "keep_alive":
            # echo the id exactly; a wrong one disconnects with "timeout"
            await send("keep_alive", {"keepAliveId": int(data["keepAliveId"])})
            self._last_keep_alive = time.time()
        elif name == "ping":
            await send("pong", {"id": int(data["id"])})
        elif name == "position":
            teleport_id = self.player.on_teleport(data)
            await send("teleport_confirm", {"teleportId": teleport_id})
            self.events.emit("move", self.player.position)
        elif name == "login":
            self._on_login(pkt)
        elif name == "respawn":
            self._on_respawn(data)
        elif name == "game_state_change":
            if data.get("reason") == "change_game_mode":
                self.player.on_game_mode(int(data.get("gameMode") or 0))
        elif name == "abilities":
            self._on_abilities(data)
        elif name == "update_health":
            self.entities.on_health(data)
            entity = self.entities.get(self.player.entity_id)
            health = float(data.get("health") or 0.0)
            self.player.set_vitals(health, float(data.get("food") or 0.0))
            if entity is not None:
                self.player.set_vitals(entity.health, entity.food)
            if health <= 0.0:
                # monotonic, to match the deadline check in _maybe_respawn
                if self._dead_since is None:
                    self._dead_since = time.monotonic()
                self.events.emit("death", data)
            else:
                self._dead_since = None
        elif name == "map_chunk":
            self.world.on_map_chunk(data)
        elif name == "unload_chunk":
            self.world.on_unload_chunk(data)
        elif name == "block_change":
            self.world.on_block_change(data)
        elif name == "multi_block_change":
            self.world.on_multi_block_change(data)
        elif name == "chunk_biomes":
            self.world.on_chunk_biomes(data)
        elif name == "update_light":
            self.world.on_light_update(data)
        elif name == "update_view_position":
            self.world.on_view_position(int(data.get("chunkX", 0)), int(data.get("chunkZ", 0)))
        elif name == "update_time":
            self.world_age = int(data.get("age", 0))
            self.time_of_day = int(data.get("time", 0)) % 24000
        elif name in ("rel_entity_move", "entity_look", "entity_move_look"):
            self.entities.on_move(
                data,
                dx=data.get("dX", 0) if name != "entity_look" else 0,
                dy=data.get("dY", 0) if name != "entity_look" else 0,
                dz=data.get("dZ", 0) if name != "entity_look" else 0,
                yaw=data.get("yaw"), pitch=data.get("pitch"),
                on_ground=data.get("onGround"))
        elif name == "entity_teleport":
            self.entities.on_teleport(data)
        elif name == "entity_head_rotation":
            self.entities.on_head_rotation(data)
        elif name == "entity_velocity":
            self.entities.on_velocity(data)
        elif name == "entity_metadata":
            self.entities.on_metadata(data)
        elif name == "entity_equipment":
            self.entities.on_equipment(data)
        elif name == "entity_update_attributes":
            self.entities.on_attributes(data)
        elif name == "entity_destroy":
            self.entities.on_destroy(data)
        elif name == "attach_entity":
            self.entities.on_attach(data)
        elif name == "set_passengers":
            self.entities.on_set_passengers(data)
            self._sync_mounted()
        elif name == "spawn_entity":
            self.entities.on_spawn(data)
        elif name == "spawn_entity_experience_orb":
            self.entities.on_spawn_experience_orb(data)
        elif name == "player_info":
            self._on_player_info(data)
        elif name == "player_remove":
            self.entities.on_player_info("remove_player", data)
        elif name == "set_slot":
            self.inventory.on_set_slot(data)
        elif name == "window_items":
            self.inventory.on_window_items(data)
        elif name == "open_window":
            self.inventory.on_open_window(data)
        elif name == "close_window":
            self.inventory.on_close_window(data)
        elif name == "held_item_slot":
            self.inventory.on_held_slot(data)
        elif name == "craft_progress_bar":
            self.inventory.on_craft_progress(data)
        elif name == "craft_recipe_response":
            self.inventory.on_craft_result(data)
        elif name == "declare_recipes":
            self._on_recipes(data)
        elif name == "declare_commands":
            self.player.remember_commands(_command_names(data))
        elif name == "acknowledge_player_digging":
            self.player.pending_acks.discard(int(data.get("sequenceId", 0)))
        elif name == "block_break_animation":
            self.events.emit("digging", data)
        elif name in ("system_chat", "player_chat", "profileless_chat", "action_bar"):
            self._on_chat(name, data)
        elif name == "custom_payload":
            self.conn.on_custom_payload(pkt, "play")
        elif name == "disconnect":
            self.conn.close_reason = str(data.get("reason"))
        elif name not in IGNORED:
            # a packet we do not model yet is worth knowing about, once
            if self.packets_seen[name] == 1:
                log.debug("unhandled play packet: %s", name)
        self._resolve_waiters(pkt)
        self.events.emit("packet", pkt)
        self.events.emit(name, data)
        await self._maybe_respawn()

    # -- inbound sub-handlers -------------------------------------------
    def _on_login(self, pkt: Packet) -> None:
        data = pkt.data if isinstance(pkt.data, dict) else {}
        entity_id = int(data.get("entityId") or 0)
        self.player.entity_id = entity_id
        uuid = self.login_result.profile.uuid if self.login_result else None
        self.entities.mark_self(entity_id, uuid)
        state = data.get("worldState") or {}
        dimension = self.world.registries.dimension_type(int(state.get("dimension") or 0))
        self.world.configure(state, dimension or None)
        # SpawnInfo.gamemode is a mapper, so it arrives as a name
        self.player.on_game_mode(state.get("gamemode") or "survival")

    def _on_respawn(self, data: dict) -> None:
        state = data.get("worldState") or {}
        self.world.configure(state, None)
        self.world.chunks.clear()
        self.world.block_entities.clear()
        self.world.light.clear()
        self.entities.reset(self.player.entity_id)
        self.inventory.slots.clear()
        self.inventory.windows.clear()
        self.player.velocity = (0.0, 0.0, 0.0)
        self.player.on_ground = False
        self._dead_since = None
        # "respawn" is already emitted generically for the packet itself; this
        # one marks the client-side state reset so listeners can tell them apart
        self.events.emit("respawned", state)

    def _on_abilities(self, data: dict) -> None:
        flags = int(data.get("flags") or 0)
        self.player.abilities = flags
        self.player.flying = bool(flags & 0x02)
        self.player.on_game_mode(self.player.game_mode)

    def _on_player_info(self, data: dict) -> None:
        actions = data.get("action") or {}
        names = [name for name, on in actions.items() if on] if isinstance(actions, dict) else [str(actions)]
        for entry in data.get("data") or ():
            for action in names or ("update_player",):
                self.entities.on_player_info(action, entry)

    def _on_recipes(self, data: dict) -> None:
        # declare_recipes entries are {"name": "...", "type": {...}, ...}
        for recipe in data.get("recipes") or ():
            ident = recipe.get("name") if isinstance(recipe, dict) else None
            if ident:
                self.recipes[str(ident)] = recipe

    def _on_chat(self, name: str, data: dict) -> None:
        record = {"at": time.time(), "kind": name, "source": None, "text": ""}
        if name == "player_chat":
            record["text"] = str(data.get("plainMessage") or "")
            record["source"] = str(data.get("senderName") or data.get("senderUuid") or "")
        elif name == "profileless_chat":
            record["text"] = _flatten(data.get("message"))
            record["source"] = _flatten(data.get("name")) or None
        elif name == "action_bar":
            record["text"] = _flatten(data.get("text"))
        else:
            record["text"] = _flatten(data.get("content"))
            record["source"] = "system"
        record["data"] = data
        self.chat.append(record)
        self.events.emit("chat", record)

    def _sync_mounted(self) -> None:
        rider = self.entities.get(self.player.entity_id)
        passengers = getattr(rider, "passengers", None) or ()
        self.player.mounted = int(passengers[0]) if passengers else None

    async def _maybe_respawn(self) -> None:
        """Send the respawn command once we have been dead for a moment.

        The vanilla client waits for the death screen; an agent bot just wants
        to be alive again.  If the server ignores us the timer re-arms and the
        next attempt happens another RESPAWN_DELAY seconds later.
        """
        if not self.auto_respawn or self._dead_since is None:
            return
        if time.monotonic() - self._dead_since < RESPAWN_DELAY:
            return
        self._dead_since = time.monotonic()
        if await self.player.respawn():
            self.events.emit("respawning", None)

    # ------------------------------------------------------------------
    # the tick loop
    # ------------------------------------------------------------------
    async def _loop(self) -> None:
        next_tick = time.monotonic()
        period = 1.0 / TPS
        while self.started and not self.conn.closed:
            next_tick += period
            try:
                await self.player.tick()
            except Exception as exc:  # noqa: BLE001
                self.errors.append(f"tick: {type(exc).__name__}: {exc}")
            # packet-driven respawn alone can stall if a dead player stops
            # receiving update_health
            try:
                await self._maybe_respawn()
            except Exception as exc:  # noqa: BLE001
                self.errors.append(f"respawn: {type(exc).__name__}: {exc}")
            for listener in list(self._on_listeners):
                try:
                    listener(self)
                except Exception:  # noqa: BLE001
                    log.exception("tick listener failed")
            delay = next_tick - time.monotonic()
            if delay > 0:
                await asyncio.sleep(delay)
            else:  # we fell behind; drop the backlog instead of burst-sending
                next_tick = time.monotonic()

    def every_tick(self, listener: Callable[["Bot"], None]) -> Callable:
        self._on_listeners.append(listener)
        return listener

    # ------------------------------------------------------------------
    # snapshots for the agent layer
    # ------------------------------------------------------------------
    def observe(self, radius: int = 16) -> dict:
        position = self.player.position
        return {
            "player": self.player.summary(),
            "vitals": {
                "health": self.player.health,
                "maxHealth": (self.entities.get(self.player.entity_id).max_health
                               if self.entities.get(self.player.entity_id) else None),
                "food": self.player.food,
                "air": self.player.air,
                "gameMode": self.player.game_mode,
            },
            "inventory": self.inventory.summary(),
            "around": {
                "blocks": self.world.nearby_summary(position, min(radius, 8)),
                "entities": self.entities.summary(position, radius),
            },
            "chat": list(self.chat)[-5:],
            "time": {"age": self.world_age, "day": self.time_of_day},
            "chunks": self.world.loaded_chunk_count(),
            "connection": {"rx": self.conn.stats["rx"], "tx": self.conn.stats["tx"],
                           "decodeErrors": len(self.conn.decode_errors),
                           "closed": self.conn.closed},
        }

    def status(self) -> dict:
        return {
            "connected": self.connected, "started": self.started,
            "closed": self.conn.closed, "reason": self.conn.close_reason,
            "stats": self.conn.stats, "errors": self.errors[-5:],
            "playerErrors": self.player.errors[-5:],
            "inventoryErrors": self.inventory.errors[-5:],
            "worldErrors": self.world.errors[-5:],
        }


def _command_names(data: dict) -> list[str]:
    """Root command names from ``declare_commands``.

    The literal lives in ``extraNodeData.name`` -- ``node["name"]`` does not
    exist, which is why a naive read of the tree comes back all ``None``.
    """
    nodes = data.get("nodes") or []
    try:
        root = nodes[int(data.get("rootIndex", 0))]
    except (IndexError, TypeError, ValueError):
        return []
    names = []
    for index in root.get("children") or ():
        try:
            node = nodes[int(index)]
        except (IndexError, TypeError, ValueError):
            continue
        extra = node.get("extraNodeData") or {}
        name = extra.get("name") or node.get("name")
        if name:
            names.append(str(name))
    return names


def _flatten(component: Any) -> str:
    """Chat components are nested NBT; pull out something readable."""
    if component is None:
        return ""
    if isinstance(component, str):
        return component
    if isinstance(component, (int, float)):
        return str(component)
    if isinstance(component, (list, tuple)):
        return "".join(_flatten(part) for part in component)
    if isinstance(component, dict):
        text = str(component.get("text") or "")
        if "translate" in component:
            args = component.get("with") or component.get("arguments") or ()
            text += f"[{component['translate']}"
            if args:
                text += " " + ",".join(_flatten(a) for a in args)
            text += "]"
        for part in component.get("extra") or ():
            text += _flatten(part)
        if "value" in component and not text:
            return _flatten(component["value"])
        return text
    return str(component)
