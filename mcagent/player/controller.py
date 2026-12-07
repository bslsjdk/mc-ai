"""Every serverbound action a player can take, on top of the schema codec.

The packet field names below come from the vendored 1.21.1 schema and were
checked against a live server (see ``docs/protocol-notes.md``).  Two things are
easy to get wrong and are handled once, here:

* ``position`` is a bitfield whose fields are laid out ``x, z, y`` -- a plain
  ``(x, y, z)`` tuple silently swaps the last two, so everything goes through
  :func:`_pos`, which only accepts mappings or length-3 sequences it names
  itself.
* ``block_dig.status`` and ``block_place.direction`` are bare varints, not
  mappers: names have to be translated by hand (:data:`DIG`, :data:`FACES`).

Movement is driven by :mod:`mcagent.player.physics`; :meth:`PlayerController.tick`
steps the world one client tick and sends whatever packet the change implies.
"""

from __future__ import annotations

import asyncio
import math
import time
from typing import Any, Iterable

from . import inventory as inv
from .physics import EYE_HEIGHT, PLAYER_SPEED, Physics, input_vector

# --------------------------------------------------------------------------
# enums the schema does not name for us
# --------------------------------------------------------------------------

#: ``block_dig.status`` / the dig sequence used by ``block_place`` and ``use_item``.
DIG = {
    "start": 0,
    "abort": 1,
    "finish": 2,
    "drop_stack": 3,   # Q: throw the whole held stack
    "drop_one": 4,     # Ctrl+Q: throw one
    "release": 5,      # bow/rod release, "shoot"
    "swap_hands": 6,   # F
}

#: ``block_place.direction`` -- the face of the block we click on.
FACES = {
    "down": 0,
    "up": 1,
    "north": 2,
    "south": 3,
    "west": 4,
    "east": 5,
}
FACE_VECTORS = {
    "down": (0, -1, 0),
    "up": (0, 1, 0),
    "north": (0, 0, -1),
    "south": (0, 0, 1),
    "west": (-1, 0, 0),
    "east": (1, 0, 0),
}

#: ``SpawnInfo.gamemode`` and ``game_state_change`` both mean these four.
GAME_MODES = ("survival", "creative", "adventure", "spectator")

#: 1.21 ``ContainerClickType`` values.
CLICK = {
    "pick": 0,          # left click / start shift-click
    "shift": 1,         # quick move between inventories
    "number": 2,        # swap with hotbar slot mouseButton
    "clone": 3,         # creative: pick stack onto cursor
    "throw": 4,         # drop; mouseButton 1 = whole stack, 0 = one item
    "drag": 5,          # multi-slot drag; mouseButton is a button bitmask
    "subtask": 6,       # drag continuation (legacy)
}
DRAG_DONE = 5           # 1.21 ends a drag with another mode-5 packet
DRAG_BUTTONS = {"left": 0, "right": 1, "middle": 2}

#: ``abilities.flags`` bits (``ServerboundPlayerAbilitiesPacket``).
ABILITY_BITS = {"invulnerable": 0x01, "flying": 0x02, "allow_flying": 0x04, "creative": 0x08}

#: ``resource_pack_receive.result`` -- any other value fails to decode server-side.
PACK_RESULTS = {
    "loaded": 0,
    "declined": 1,
    "failed_download": 10,
    "discard": 11,
    "downloaded": 12,
    "invalid_url": 13,
}

#: ``client_command`` is a mapper, so names are accepted directly.
RESPAWN = "perform_respawn"

TICK = 0.05  # 20 tps


def _pos(value: Any) -> dict[str, int]:
    """Normalise a block position into the ``{"x", "y", "z"}`` the codec wants."""
    if value is None:
        raise ValueError("position required")
    if isinstance(value, dict):
        return {"x": int(value.get("x", 0)), "y": int(value.get("y", 0)), "z": int(value.get("z", 0))}
    if hasattr(value, "x") and hasattr(value, "y") and hasattr(value, "z"):
        return {"x": int(value.x), "y": int(value.y), "z": int(value.z)}
    if isinstance(value, (tuple, list)) and len(value) == 3:
        return {"x": int(value[0]), "y": int(value[1]), "z": int(value[2])}
    raise TypeError(f"cannot read a position out of {value!r}")


def _face(value: Any) -> int:
    """Accept ``"up"``, ``1``, or a vector such as ``(0, 1, 0)``."""
    if isinstance(value, str):
        key = value.lower()
        if key not in FACES:
            raise ValueError(f"unknown face {value!r}")
        return FACES[key]
    if isinstance(value, (tuple, list)) and len(value) == 3:
        for name, vec in FACE_VECTORS.items():
            if tuple(int(c) for c in value) == vec:
                return FACES[name]
        raise ValueError(f"not a face vector: {value!r}")
    return int(value)


def _yaw_pitch(eye: tuple[float, float, float], target: tuple[float, float, float]) -> tuple[float, float]:
    """Look angles for ``eye -> target``, in vanilla degrees (yaw 0 = +Z / south)."""
    dx = target[0] - eye[0]
    dy = target[1] - eye[1]
    dz = target[2] - eye[2]
    horizontal = math.hypot(dx, dz)
    yaw = _wrap(math.degrees(math.atan2(-dx, dz)))
    pitch = -math.degrees(math.atan2(dy, horizontal)) if (horizontal or dy) else 0.0
    return yaw, max(-90.0, min(90.0, pitch))


def _wrap(value: float) -> float:
    return (value + 180.0) % 360.0 - 180.0


class PlayerController:
    """The player's hands and feet: local prediction plus serverbound packets.

    ``world``, ``entities`` and ``inventory`` are optional so the controller can
    be driven before the bot has finished wiring them up, but mining, placing
    and item selection all get much smarter when they are present.
    """

    def __init__(self, connection, *, world=None, entities=None, inventory=None,
                 items=None, name: str = "Agent", auto_confirm_teleport: bool = True):
        self.conn = connection
        self.world = world
        self.entities = entities
        self.inventory = inventory
        self.items = items or (inventory.items if inventory is not None else None)
        self.name = name
        self.auto_confirm_teleport = auto_confirm_teleport

        # -- predicted state -----------------------------------------------
        self.position: tuple[float, float, float] = (0.0, 0.0, 0.0)
        self.velocity: tuple[float, float, float] = (0.0, 0.0, 0.0)
        self.yaw = 0.0
        self.pitch = 0.0
        self.on_ground = False
        self.entity_id = 0           # from ``spawn`` (entityId) at enter-play
        self.teleport_id = 0
        self.pending_settle = False  # wait for chunks before dropping onto the floor
        self.game_mode = 0
        self.flying = False
        self.abilities = 0
        self.health: float | None = None
        self.food: float | None = None
        self.air: int | None = None

        # -- input ---------------------------------------------------------
        self.forward = 0.0
        self.strafe = 0.0
        self.jump = False
        self.sneaking = False
        self.sprinting = False
        self.vertical = 0.0          # creative/spectator flight
        self.mounted: int | None = None

        # -- bookkeeping ---------------------------------------------------
        self.sequence = 0            # shared dig/place/use counter
        self.tick_count = 0
        self.last_position_sent: tuple | None = None
        self.pending_acks: set[int] = set()
        self.dig_target: dict | None = None
        self.commands: list[str] = []
        self.actions_log: list[tuple[str, dict]] = []
        self.errors: list[str] = []
        self.physics = Physics(world) if world is not None else None
        #: set by Bot so packet waits do not race its receive pump
        self.waiter = None
        self._sent = 0

    # ------------------------------------------------------------------
    # plumbing
    # ------------------------------------------------------------------
    async def _send(self, name: str, payload: dict | None = None) -> bool:
        try:
            await self.conn.send(name, payload or {})
        except Exception as exc:  # a closed socket must not crash the tick loop
            self.errors.append(f"{name}: {type(exc).__name__}: {exc}")
            return False
        self._sent += 1
        if len(self.actions_log) < 500:
            self.actions_log.append((name, payload or {}))
        return True

    def next_sequence(self) -> int:
        self.sequence += 1
        return self.sequence

    async def _await_packet(self, *names: str, timeout: float = 3.0):
        """Wait for an inbound packet without racing whoever else is reading.

        A :class:`~mcagent.bot.Bot` owns the receive queue, so it installs a
        ``waiter`` here; a bare connection (tests, probes) still uses
        ``Connection.expect``.
        """
        if self.waiter is not None:
            return await self.waiter(*names, timeout=timeout)
        return await self.conn.expect(*names, timeout=timeout)

    # -- geometry -------------------------------------------------------
    @property
    def eye_position(self) -> tuple[float, float, float]:
        sneak_drop = 0.12 if self.sneaking else 0.0
        return (self.position[0], self.position[1] + EYE_HEIGHT - sneak_drop, self.position[2])

    def block_position(self) -> dict[str, int]:
        x, y, z = self.position
        return {"x": math.floor(x), "y": math.floor(y), "z": math.floor(z)}

    def distance_to(self, other: Any) -> float:
        ox, oy, oz = _target_point(other)
        x, y, z = self.position
        return math.sqrt((x - ox) ** 2 + (y - oy) ** 2 + (z - oz) ** 2)

    def in_range(self, other: Any, reach: float = 4.5) -> bool:
        return self.distance_to(other) <= reach

    async def look_at(self, target: Any, *, send: bool = True) -> tuple[float, float]:
        """Turn the head toward a block, entity or point."""
        self.yaw, self.pitch = _yaw_pitch(self.eye_position, _target_point(target))
        if send:
            await self.send_position(force=True)
        return self.yaw, self.pitch

    def face_block(self, pos: Any) -> str:
        """Which face of ``pos`` we would be clicking, from where we stand."""
        px, py, pz = _target_point(pos)
        ex, ey, ez = self.eye_position
        dx, dy, dz = px - ex, py - ey, pz - ez
        ax, ay, az = abs(dx), abs(dy), abs(dz)
        if ax >= ay and ax >= az:
            return "west" if dx > 0 else "east"
        if ay >= az:
            return "down" if dy > 0 else "up"
        return "north" if dz > 0 else "south"

    # ------------------------------------------------------------------
    # state fed by inbound packets
    # ------------------------------------------------------------------
    def on_teleport(self, data: dict) -> int:
        """Adopt the server's position and return the id to confirm.

        ``flags`` is a ``PositionUpdateRelatives`` bitfield: a set bit means the
        matching component in this packet is an *offset* from where we are.
        """
        flags = _flag_names(data.get("flags"))
        old = self.position
        x = old[0] + float(data.get("x", 0.0)) if "x" in flags else float(data.get("x", 0.0))
        y = old[1] + float(data.get("y", 0.0)) if "y" in flags else float(data.get("y", 0.0))
        z = old[2] + float(data.get("z", 0.0)) if "z" in flags else float(data.get("z", 0.0))
        self.position = (x, y, z)
        self.velocity = (0.0, 0.0, 0.0)
        yaw = float(data.get("yaw", 0.0)) + (self.yaw if "yaw" in flags else 0.0)
        self.yaw = _wrap(yaw)
        pitch = float(data.get("pitch", 0.0)) + (self.pitch if "pitch" in flags else 0.0)
        self.pitch = max(-90.0, min(90.0, pitch))
        self.on_ground = False
        # Do not settle right now: on join the chunks usually arrive after the
        # teleport, and dropping through an unloaded column buries us in bedrock.
        self.pending_settle = self.physics is not None
        self.teleport_id = int(data.get("teleportId", 0))
        self.last_position_sent = None
        return self.teleport_id

    async def confirm_teleport(self, teleport_id: int | None = None) -> None:
        await self._send("teleport_confirm", {
            "teleportId": self.teleport_id if teleport_id is None else int(teleport_id)})

    def on_game_mode(self, mode: Any) -> None:
        """Accept the numeric id or the mapper name the schema decodes to."""
        if isinstance(mode, str):
            mode = GAME_MODES.index(mode) if mode in GAME_MODES else 0
        self.game_mode = int(mode)

    @property
    def game_mode_name(self) -> str:
        return GAME_MODES[self.game_mode] if 0 <= self.game_mode < len(GAME_MODES) else "unknown"

    def set_vitals(self, health: float | None = None, food: float | None = None) -> None:
        if health is not None:
            self.health = health
        if food is not None:
            self.food = food

    def remember_commands(self, names: Iterable[str]) -> None:
        self.commands = sorted(set(names))

    # ------------------------------------------------------------------
    # movement
    # ------------------------------------------------------------------
    async def set_input(self, *, forward: float | None = None, strafe: float | None = None,
                        jump: bool | None = None, sneak: bool | None = None,
                        sprint: bool | None = None, vertical: float | None = None) -> None:
        """Change movement input; sneak and sprint are reported to the server."""
        if forward is not None:
            self.forward = max(-1.0, min(1.0, float(forward)))
        if strafe is not None:
            self.strafe = max(-1.0, min(1.0, float(strafe)))
        if jump is not None:
            self.jump = bool(jump)
        if vertical is not None:
            self.vertical = max(-1.0, min(1.0, float(vertical)))
        if sneak is not None and bool(sneak) != self.sneaking:
            await self._player_command("start_sneaking" if sneak else "stop_sneaking")
            self.sneaking = bool(sneak)
            if self.sneaking and self.sprinting:  # vanilla drops sprint to sneak
                await self._player_command("stop_sprinting")
                self.sprinting = False
        if sprint is not None:
            wanted = bool(sprint) and not self.sneaking
            if wanted != self.sprinting:
                await self._player_command("start_sprinting" if wanted else "stop_sprinting")
                self.sprinting = wanted

    async def _player_command(self, action: str, jump_boost: int = 0) -> None:
        """``entity_action`` -- the packet vanilla calls PlayerCommand."""
        await self._send("entity_action", {"entityId": self.entity_id,
                                           "actionId": action, "jumpBoost": int(jump_boost)})

    async def stop(self) -> None:
        """Release every input; used before digging or placing."""
        self.forward = self.strafe = self.vertical = 0.0
        self.jump = False
        if self.sprinting:
            await self._player_command("stop_sprinting")
            self.sprinting = False

    async def walk(self, direction: str = "forward") -> None:
        """``forward``/``back``/``left``/``right``/``stop`` relative to the view;
        ``north``/``south``/``east``/``west`` turn to face that way first."""
        relative = {"forward": (1.0, 0.0), "back": (-1.0, 0.0), "left": (0.0, -1.0),
                    "right": (0.0, 1.0), "stop": (0.0, 0.0)}
        if direction in relative:
            self.forward, self.strafe = relative[direction]
            return
        # yaw 0 = +Z = south, and increases counter-clockwise (90 = west)
        self.yaw = {"north": 180.0, "south": 0.0, "west": 90.0, "east": -90.0}[direction]
        self.pitch = 0.0
        self.forward, self.strafe = 1.0, 0.0
        await self.send_position(force=True)

    async def hop(self, forward: bool = True) -> None:
        """Jump once. ``physics`` only honours the input while grounded, so two
        ticks is enough to leave the floor without bouncing again."""
        self.jump = True
        if forward:
            self.forward = 1.0
        await asyncio.sleep(TICK * 2)
        self.jump = False

    async def send_position(self, force: bool = False) -> None:
        """Send the smallest packet that describes the current state."""
        pos = (round(self.position[0], 4), round(self.position[1], 4), round(self.position[2], 4))
        moved = self.last_position_sent is None or pos != self.last_position_sent[:3]
        turned = (self.last_position_sent is None
                  or (round(self.yaw, 2), round(self.pitch, 2)) != self.last_position_sent[3:])
        if not force and not moved and not turned:
            return
        base = {"x": self.position[0], "y": self.position[1], "z": self.position[2],
                "onGround": self.on_ground}
        if moved and turned:
            payload = dict(base, yaw=self.yaw, pitch=self.pitch)
            name = "position_look"
        elif moved:
            name, payload = "position", base
        else:
            name = "look"
            payload = {"yaw": self.yaw, "pitch": self.pitch, "onGround": self.on_ground}
        await self._send(name, payload)
        self.last_position_sent = pos + (round(self.yaw, 2), round(self.pitch, 2))

    async def tick(self, *, send: bool = True) -> tuple[float, float, float]:
        """One client tick: predict the step, then tell the server about it."""
        self.tick_count += 1
        if self.world is not None and not self.world.is_loaded(
                math.floor(self.position[0]), math.floor(self.position[2])):
            # Nothing is loaded under us -- freeze instead of falling into the
            # void, which is what a real client does while it waits for chunks.
            self.velocity = (0.0, 0.0, 0.0)
            self.on_ground = False
            return self.position
        if self.pending_settle and self.physics is not None:
            self.position, self.on_ground = self.physics.settle(self.position)
            self.pending_settle = False
        if self.physics is not None:
            speed = self._movement_speed()
            in_water = self._in_water()
            self.position, self.velocity, self.on_ground = self.physics.tick(
                self.position, self.velocity,
                on_ground=self.on_ground, forward=self.forward, strafe=self.strafe,
                yaw=self.yaw, jump=self.jump or (self.flying and self.vertical > 0),
                sneak=self.sneaking, sprint=self.sprinting, flying=self.flying,
                in_water=in_water, speed=speed, vertical=self.vertical)
        else:
            # no world model yet: fly in a straight line so the position stays sane
            ax, az = input_vector(self.yaw, self.forward, self.strafe)
            step = self._movement_speed() * 2.2
            self.position = (self.position[0] + ax * step, self.position[1],
                             self.position[2] + az * step)
        if self.mounted is not None and send:
            await self._send("vehicle_move", {"x": self.position[0], "y": self.position[1],
                                              "z": self.position[2], "yaw": self.yaw,
                                              "pitch": self.pitch})
        elif send:
            await self.send_position()
        return self.position

    def _movement_speed(self) -> float:
        if self.inventory is None or self.entities is None:
            return PLAYER_SPEED
        entity = self.entities.get(self.entity_id) if self.entity_id else None
        if entity is None:
            return PLAYER_SPEED
        return float(entity.attributes.get("generic.movement_speed", PLAYER_SPEED))

    def _in_water(self) -> bool:
        if self.world is None:
            return False
        x, y, z = self.position
        block = self.world.get_block(math.floor(x), math.floor(y + 0.1), math.floor(z))
        return bool(block and ("water" in block or "lava" in block))

    # -- flight / abilities --------------------------------------------
    async def set_flying(self, enabled: bool) -> bool:
        if enabled and not (self.abilities & ABILITY_BITS["allow_flying"]) and self.game_mode not in (1, 3):
            self.errors.append("flight not allowed")
            return False
        self.flying = bool(enabled)
        await self.update_abilities()
        return True

    async def update_abilities(self) -> None:
        flags = self.abilities & ~(ABILITY_BITS["flying"] | ABILITY_BITS["invulnerable"]
                                   | ABILITY_BITS["creative"])
        if self.flying:
            flags |= ABILITY_BITS["flying"]
        if self.game_mode == 1:
            flags |= ABILITY_BITS["creative"] | ABILITY_BITS["invulnerable"] | ABILITY_BITS["allow_flying"]
        self.abilities = flags
        await self._send("abilities", {"flags": flags})

    async def set_abilities(self, *, invulnerable: bool | None = None, flying: bool | None = None,
                            allow_flying: bool | None = None, creative: bool | None = None) -> None:
        flags = self.abilities
        for key, value in (("invulnerable", invulnerable), ("flying", flying),
                           ("allow_flying", allow_flying), ("creative", creative)):
            if value is None:
                continue
            if value:
                flags |= ABILITY_BITS[key]
            else:
                flags &= ~ABILITY_BITS[key]
        self.abilities = flags
        self.flying = bool(flags & ABILITY_BITS["flying"])
        await self._send("abilities", {"flags": flags})

    async def set_settings(self, *, locale: str | None = None, view_distance: int | None = None,
                           skin_parts: int | None = None, main_hand: int | None = None,
                           chat_colors: bool | None = None, text_filtering: bool | None = None,
                           server_listing: bool | None = None) -> None:
        payload = {
            "locale": locale or "en_us",
            "viewDistance": max(-1, min(32, int(view_distance if view_distance is not None else 8))),
            "chatFlags": 0,
            "chatColors": True if chat_colors is None else bool(chat_colors),
            "skinParts": 0xFF if skin_parts is None else int(skin_parts),
            "mainHand": 0 if main_hand is None else int(main_hand),
            "enableTextFiltering": bool(text_filtering),
            "enableServerListing": True if server_listing is None else bool(server_listing),
        }
        await self._send("settings", payload)

    # ------------------------------------------------------------------
    # looking and using
    # ------------------------------------------------------------------
    async def swing(self, hand: str | int = "main") -> None:
        await self._send("arm_animation", {"hand": _hand(hand)})

    async def use_hand(self, hand: str | int = "main") -> dict:
        """Right-click with an item in the air (eat, draw a bow, throw a potion)."""
        sequence = self.next_sequence()
        await self._send("use_item", {
            "hand": _hand(hand), "sequence": sequence,
            "rotation": {"x": self.yaw, "y": self.pitch}})
        return {"sequence": sequence}

    async def release_use(self, hand: str | int = "main") -> None:
        """Bow/rod/trident release: ``block_dig`` status 5."""
        await self._send("block_dig", {
            "status": DIG["release"], "location": self.block_position(), "face": 0,
            "sequence": self.next_sequence()})

    async def place(self, pos: Any, face: Any = None, *, cursor: tuple[float, float, float] = (0.5, 0.5, 0.5),
                    hand: str | int = "main", inside: bool = False, swing: bool = True,
                    look: bool = True) -> dict:
        """Click block ``pos`` on ``face`` at the in-block ``cursor`` point."""
        p = _pos(pos)
        if face is None:
            face = self.face_block(p)
        if look and self.world is not None:
            await self.look_at(p, send=False)
        sequence = self.next_sequence()
        await self._send("block_place", {
            "hand": _hand(hand), "location": p, "direction": _face(face),
            "cursorX": float(cursor[0]), "cursorY": float(cursor[1]), "cursorZ": float(cursor[2]),
            "insideBlock": bool(inside), "sequence": sequence})
        if swing:
            await self.swing(hand)
        return {"sequence": sequence, "face": face}

    async def use_block(self, pos: Any, face: Any = None, **kwargs) -> dict:
        """Open a chest / press a button / turn a crank -- same packet, air cursor."""
        kwargs.setdefault("swing", False)
        return await self.place(pos, face, **kwargs)

    async def attack(self, target: Any, *, hand: str | int = "main", sneak: bool | None = None) -> None:
        await self._send("use_entity", {
            "target": _entity_id(target), "mouse": 1, "hand": _hand(hand),
            "sneaking": self.sneaking if sneak is None else bool(sneak)})

    async def interact(self, target: Any, *, hand: str | int = "main", sneak: bool | None = None) -> None:
        """Right-click an entity: breed, tame, shear, milk, ride, trade."""
        await self._send("use_entity", {
            "target": _entity_id(target), "mouse": 0, "hand": _hand(hand),
            "sneaking": self.sneaking if sneak is None else bool(sneak)})

    async def interact_at(self, target: Any, point: tuple[float, float, float],
                          *, hand: str | int = "main") -> None:
        """Mouse a specific hit-box coordinate (what the client does for boats/minecarts)."""
        await self._send("use_entity", {
            "target": _entity_id(target), "mouse": 2, "x": float(point[0]),
            "y": float(point[1]), "z": float(point[2]), "hand": _hand(hand),
            "sneaking": self.sneaking})

    # ------------------------------------------------------------------
    # mining
    # ------------------------------------------------------------------
    async def dig_start(self, pos: Any, face: Any = 255) -> dict:
        sequence = self.next_sequence()
        self.pending_acks.add(sequence)
        await self._send("block_dig", {
            "status": DIG["start"], "location": _pos(pos), "face": int(face),
            "sequence": sequence})
        self.dig_target = {"pos": _pos(pos), "sequence": sequence, "started_at": time.time()}
        return self.dig_target

    async def dig_abort(self) -> None:
        if not self.dig_target:
            return
        await self._send("block_dig", {
            "status": DIG["abort"], "location": self.dig_target["pos"], "face": 255,
            "sequence": self.next_sequence()})
        self.dig_target = None

    async def dig_finish(self, pos: Any | None = None, face: Any = 255) -> None:
        target = self.dig_target or {"pos": _pos(pos)}
        await self._send("block_dig", {
            "status": DIG["finish"], "location": _pos(pos or target["pos"]), "face": int(face),
            "sequence": self.next_sequence()})
        self.dig_target = None

    async def dig(self, pos: Any, *, face: Any = None, best_tool: bool = True,
                  wait: bool = True, timeout: float = 20.0) -> dict:
        """Break one block: pick a tool, start, hold for the estimated ticks, stop.

        ``items.dig`` gives the same number vanilla computes, so waiting that
        long before sending ``finish`` is what the server expects; sending
        ``finish`` too early simply fails the break.
        """
        p = _pos(pos)
        if face is None:
            face = _face(self.face_block(p))
        if self.world is not None and not self.world.is_loaded(p["x"], p["z"]):
            return {"ok": False, "reason": "chunk not loaded", "pos": p}
        block = self.world.block_info(p["x"], p["y"], p["z"]) if self.world else None
        if block is None:
            return {"ok": False, "reason": "unknown block", "pos": p}
        if not block.diggable or block.hardness < 0:
            return {"ok": False, "reason": f"unbreakable ({block.name})", "pos": p}

        tool = None
        estimate = None
        if self.items is not None:
            if best_tool and self.inventory is not None:
                held_ids = [stack.item_id for stack in self.inventory.hotbar()
                            if not stack.is_air]
                tool, estimate = self.items.best_tool(block, held_ids)
                if tool is not None:
                    slot = self._hotbar_slot_of(tool)
                    if slot is not None and slot != self.inventory.held:
                        await self.select_hotbar(slot)
            if estimate is None:
                held = self.inventory.held_stack().item_id if self.inventory else None
                estimate = self.items.dig(block, held, on_ground=self.on_ground,
                                          creative=self.game_mode == 1)
        ticks = max(1, int(getattr(estimate, "ticks", 1) or 1)) if estimate else 1
        if getattr(estimate, "instant", False) and self.game_mode != 1:
            ticks = 1

        await self.look_at(p, send=False)
        await self.dig_start(p, face)
        await self.swing()
        if wait:
            for _ in range(ticks):
                await asyncio.sleep(TICK)
        await self.dig_finish(p, face)
        if self.world is not None:
            broken = lambda: self.world.get_block(p["x"], p["y"], p["z"]) != block.name  # noqa: E731
            gone = broken()
            if not gone and wait:
                # the break is the server's decision: the block_change lands a
                # round trip after the finish packet, so wait for it briefly
                deadline = time.monotonic() + 0.6
                while not gone and time.monotonic() < deadline:
                    await asyncio.sleep(TICK)
                    gone = broken()
            return {"ok": gone, "pos": p, "block": block.name, "ticks": ticks,
                    "tool": self.items.name(tool) if tool and self.items else None,
                    "harvestable": bool(getattr(estimate, "harvestable", True))}
        return {"ok": True, "pos": p, "block": block.name, "ticks": ticks}

    def _hotbar_slot_of(self, item_id: int) -> int | None:
        if self.inventory is None:
            return None
        for index, stack in enumerate(self.inventory.hotbar()):
            if stack.item_id == item_id and stack.count:
                return index
        return None

    async def drop_item(self, *, whole_stack: bool = True, hand: str | int = "main") -> None:
        await self._send("block_dig", {
            "status": DIG["drop_stack" if whole_stack else "drop_one"],
            "location": self.block_position(), "face": _hand(hand),
            "sequence": self.next_sequence()})

    async def swap_hands(self) -> None:
        await self._send("block_dig", {"status": DIG["swap_hands"],
                                       "location": self.block_position(), "face": 0,
                                       "sequence": self.next_sequence()})

    # ------------------------------------------------------------------
    # inventory
    # ------------------------------------------------------------------
    async def select_hotbar(self, slot: int) -> None:
        slot = int(slot) % 9
        await self._send("held_item_slot", {"slotId": slot})
        if self.inventory is not None:
            self.inventory.held = slot

    async def click(self, slot: int, button: int = 0, mode: int | str = 0, *,
                    window: int | None = None, changed: list | None = None,
                    cursor: dict | None = None) -> bool:
        """Raw window click. ``stateId`` must be the one the server last sent."""
        state_id = self.inventory.state_id if self.inventory is not None else 0
        return await self._send("window_click", {
            "windowId": 0 if window is None else int(window),
            "stateId": state_id,
            "slot": int(slot),
            "mouseButton": int(button),
            "mode": CLICK[mode] if isinstance(mode, str) else int(mode),
            "changedSlots": list(changed or ()),
            "cursorItem": cursor if cursor is not None else {"itemCount": 0},
        })

    async def quick_move(self, slot: int, window: int | None = None) -> bool:
        """Shift-click, in ``window``'s own slot numbering."""
        return await self.click(slot, 0, "shift", window=window)

    def _current_window(self, window: int | None = None) -> int:
        if window is not None:
            return int(window)
        if self.inventory is not None and self.inventory.opened is not None:
            return int(self.inventory.opened)
        return 0

    async def stash(self, where, window: int | None = None) -> bool:
        """Shift-click one of *our* slots into the open container.

        ``where`` is a player-screen slot (``"hotbar.3"``, ``45``, ``9``); the
        container numbers the same slot differently, so this is where that
        translation happens rather than at every call site.
        """
        target = self._current_window(window)
        try:
            slot = self.inventory.to_window_slot(
                self.inventory.slot_index(where), target) if self.inventory else None
        except KeyError as exc:
            self.errors.append(str(exc))
            return False
        if slot is None:
            return False
        return await self.quick_move(slot, target)

    async def take(self, slot: int, window: int | None = None) -> bool:
        """Shift-click a container slot into our inventory."""
        return await self.quick_move(int(slot), self._current_window(window))

    async def number_click(self, slot: int, hotbar_index: int, window: int | None = None) -> bool:
        return await self.click(slot, hotbar_index, "number", window=window)

    async def throw_slot(self, slot: int, *, whole_stack: bool = False, window: int | None = None) -> bool:
        return await self.click(slot, 1 if whole_stack else 0, "throw", window=window)

    async def clone_stack(self, slot: int, window: int | None = None) -> bool:
        """Creative middle-click: pull a full stack onto the cursor."""
        return await self.click(slot, 2, "clone", window=window)

    async def drag(self, slots: list[int], *, button: str = "left", window: int | None = None) -> bool:
        """Additive drag over ``slots`` then the terminating click (both mode 5)."""
        mask = 0
        for slot in slots:
            mask |= 1 << (slot % 18)
            await self.click(-999, DRAG_BUTTONS.get(button, 0), "drag", window=window,
                             changed=[{"location": slot, "item": {"itemCount": 0}}])
        return await self.click(-999, -999, "drag", window=window)

    async def move_to(self, src: int, dst_slot: int, *, window: int | None = None,
                      dst_window: int | None = None) -> bool:
        """Pick a stack onto the cursor and drop it on another slot."""
        if not await self.click(src, 0, "pick", window=window):
            return False
        await self._sync_state()
        return await self.click(dst_slot, 0, "pick",
                                window=dst_window if dst_window is not None else window)

    async def swap_slots(self, a: int, b: int, window: int | None = None) -> bool:
        """Exchange two slots, or move ``a`` into an empty ``b``.

        Three plain clicks is exactly the mouse gesture a player makes; if ``b``
        was empty the third click picks at nothing and is a harmless no-op.
        """
        for slot in (a, b, a):
            if not await self.click(slot, 0, "pick", window=window):
                return False
            await self._sync_state()
        return True

    async def _sync_state(self, timeout: float = 0.25) -> None:
        """Wait for the server's slot reply, which carries the next state id.

        ``window_click`` echoes the state id the server last sent; reusing a
        stale one makes the server drop the click, so every multi-click helper
        pauses here.  A no-op click earns the full timeout and nothing more.
        """
        if self.inventory is None:
            await asyncio.sleep(timeout)
            return
        seen = self.inventory.state_id
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            await asyncio.sleep(TICK)
            if self.inventory.state_id != seen:
                return

    async def pick_up_cursor(self, slot: int, window: int | None = None) -> bool:
        return await self.click(slot, 0, "pick", window=window)

    async def open_block(self, pos: Any, face: Any = None, **kwargs) -> dict:
        """Right-click a container/crafting table/etc and wait for ``open_window``."""
        result = await self.use_block(pos, face, **kwargs)
        try:
            pkt = await self._await_packet("open_window", timeout=3.0)
        except (TimeoutError, ConnectionError) as exc:
            result["error"] = f"no window opened: {exc}"
            return result
        window = int(pkt.data.get("windowId", 0))
        result["windowId"] = window
        result["type"] = pkt.data.get("inventoryType")
        try:  # window_items follows immediately
            await self._await_packet("window_items", timeout=1.5)
        except (TimeoutError, ConnectionError):
            pass
        info = (self.inventory.windows.get(window) or {}) if self.inventory else {}
        result["slots"] = len(info.get("slots") or {})
        return result

    async def close_container(self, window: int | None = None) -> bool:
        target = self.inventory.opened if window is None and self.inventory is not None else window
        if target is None:
            return False
        sent = await self._send("close_window", {"windowId": int(target)})
        # A vanilla server never echoes our own close_window, so the local
        # window bookkeeping has to be dropped here rather than in
        # Inventory.on_close_window (which only runs for server-initiated
        # closes such as a block being broken under us).
        if sent and self.inventory is not None:
            self.inventory.on_close_window({"windowId": int(target)})
        return sent

    async def craft(self, recipe: str, *, window: int | None = None, make_all: bool = False) -> bool:
        """Show-and-use a recipe; the 2x2/3x3 grid still needs real clicks."""
        return await self._send("craft_recipe_request", {
            "windowId": 0 if window is None else int(window),
            "recipe": recipe, "makeAll": bool(make_all)})

    async def display_recipe(self, recipe: str) -> bool:
        return await self._send("displayed_recipe", {"recipeId": recipe})

    async def set_slot_state(self, slot: int, state: int, window: int | None = None) -> bool:
        """Toggle a furnace/blaster/smoker/stonecutter book or selection."""
        return await self._send("set_slot_state", {
            "slot_id": int(slot), "window_id": 0 if window is None else int(window),
            "state": bool(state)})

    async def set_creative_slot(self, slot: int, item: dict | None) -> bool:
        """Creative-only: write ``item`` straight into ``slot`` (or clear it)."""
        return await self._send("set_creative_slot", {"slot": int(slot),
                                                      "item": item or {"itemCount": 0}})

    async def select_item(self, name: str, *, into_slot: int | None = None) -> bool:
        """Hold ``name``, moving it into the hotbar first if it is not there."""
        if self.inventory is None or self.items is None:
            return False
        item_id = self.items.id(name)
        if item_id is None:
            return False
        index = self._hotbar_slot_of(item_id)
        if index is None:
            index = await self._to_hotbar(item_id, into_slot)
        if index is None:
            return False
        await self.select_hotbar(index)
        return True

    async def _to_hotbar(self, item_id: int, into_slot: int | None = None) -> int | None:
        """Bring one stack from the 27-slot inventory into the hotbar.

        Shift-clicking is useless here: within window 0 there is only one
        inventory, so the server ignores quick-move. Real click pairs are what
        a player does, and that is what ``swap_slots`` sends.
        """
        model = self.inventory
        if model is None:
            return None
        source = next((slot for slot, stack in model.slots.items()
                       if inv.INVENTORY_BASE <= slot < inv.HOTBAR_BASE
                       and stack.item_id == item_id and not stack.is_air), None)
        if source is None:
            return None
        target = model.held if into_slot is None else int(into_slot)
        if not 0 <= target < 9:
            return None
        destination = inv.HOTBAR_BASE + target
        if not await self.swap_slots(source, destination):
            return None
        await asyncio.sleep(0.1)
        return self._hotbar_slot_of(item_id)

    # ------------------------------------------------------------------
    # chat, commands, tabs
    # ------------------------------------------------------------------
    async def say(self, text: str, *, acknowledge: int = 0) -> bool:
        """Unsigned ``chat_message`` -- accepted while ``enforce-secure-profile`` is off."""
        return await self._send("chat_message", {
            "message": text[:256],
            "timestamp": int(time.time() * 1000),
            "salt": int.from_bytes(time.time_ns().to_bytes(8, "big")[:8], "big") & 0x7FFFFFFFFFFFFFFF,
            "signature": None,
            "offset": 0,
            "acknowledged": (acknowledge & 0xFFFFFF).to_bytes(3, "big"),
        })

    async def command(self, text: str) -> bool:
        """Run a server command. No leading slash, and only what the current
        permission level allows -- the server hides the rest of the tree, so an
        operator command from a non-op comes back as ``command.unknown.command``.
        """
        return await self._send("chat_command", {"command": text.lstrip("/")[:256]})

    async def acknowledge_chat(self, count: int) -> bool:
        """Only ever with a number the server has actually seen from us; a wrong
        count disconnects with ``chat_validation_failed``."""
        return await self._send("message_acknowledgement", {"count": int(count)})

    async def tab_complete(self, text: str, transaction_id: int = 1) -> dict:
        """Ask the server to complete ``text``; 1.21.1 answers with ``tab_complete``.

        Newer servers answer with ``chat_suggestions`` instead, so both names are
        accepted and the result is flattened to a list of strings.
        """
        await self._send("tab_complete", {"transactionId": transaction_id,
                                          "text": text.lstrip("/")})
        try:
            pkt = await self._await_packet("tab_complete", "chat_suggestions", timeout=2.0)
        except (TimeoutError, ConnectionError) as exc:
            return {"error": str(exc)}
        matches = pkt.data.get("matches")
        if matches is None:
            return {"transactionId": transaction_id,
                    "entries": list(pkt.data.get("entries") or ())}
        return {"transactionId": int(pkt.data.get("transactionId", transaction_id)),
                "start": pkt.data.get("start"), "length": pkt.data.get("length"),
                "entries": [entry.get("match") for entry in matches]}

    # ------------------------------------------------------------------
    # block entities, signs, books
    # ------------------------------------------------------------------
    async def query_block_nbt(self, pos: Any, transaction_id: int | None = None) -> dict:
        tx = self.next_sequence() if transaction_id is None else int(transaction_id)
        await self._send("query_block_nbt", {"transactionId": tx, "location": _pos(pos)})
        return await self._await_nbt(tx)

    async def query_entity_nbt(self, target: Any, transaction_id: int | None = None) -> dict:
        tx = self.next_sequence() if transaction_id is None else int(transaction_id)
        await self._send("query_entity_nbt", {"transactionId": tx,
                                              "entityId": _entity_id(target)})
        return await self._await_nbt(tx)

    async def _await_nbt(self, tx: int) -> dict:
        try:
            pkt = await self._await_packet("nbt_query_response", timeout=3.0)
        except (TimeoutError, ConnectionError) as exc:
            return {"transactionId": tx, "error": str(exc)}
        return {"transactionId": int(pkt.data.get("transactionId", tx)),
                "nbt": pkt.data.get("nbt")}

    async def write_sign(self, pos: Any, lines: Iterable[str], *, front: bool = True) -> bool:
        text = [str(line or "") for line in lines][:4]
        text += [""] * (4 - len(text))
        return await self._send("update_sign", {
            "location": _pos(pos), "isFrontText": bool(front),
            "text1": text[0], "text2": text[1], "text3": text[2], "text4": text[3]})

    async def write_book(self, pages: Iterable[str], *, hand: str | int = "main",
                         title: str | None = None) -> bool:
        return await self._send("edit_book", {"hand": _hand(hand),
                                              "pages": [str(p) for p in pages][:16],
                                              "title": title})

    async def name_item(self, name: str) -> bool:
        """Anvil rename -- the server reads the held stack, no slot argument."""
        return await self._send("name_item", {"name": name})

    async def pick_block(self, pos: Any, slot: int | None = None) -> bool:
        """Creative middle-click; the server answers with ``set_slot`` window 254."""
        return await self._send("pick_item", {"slot": int(slot if slot is not None else 0)})

    # ------------------------------------------------------------------
    # vehicles
    # ------------------------------------------------------------------
    async def steer(self, forward: float = 0.0, sideways: float = 0.0, jump: bool = False) -> bool:
        return await self._send("steer_vehicle", {"forward": float(forward),
                                                  "sideways": float(sideways),
                                                  "jump": 1 if jump else 0})

    async def steer_boat(self, left: bool = False, right: bool = False) -> bool:
        return await self._send("steer_boat", {"leftPaddle": bool(left), "rightPaddle": bool(right)})

    async def dismount(self) -> bool:
        """Sneak while mounted; that is the only way vanilla leaves a vehicle."""
        await self.set_input(sneak=True)
        self.mounted = None
        await asyncio.sleep(0.1)
        await self.set_input(sneak=False)
        return True

    # ------------------------------------------------------------------
    # lifecycle and misc
    # ------------------------------------------------------------------
    async def respawn(self) -> bool:
        return await self._send("client_command", {"actionId": RESPAWN})

    async def keep_alive(self, keep_alive_id: int) -> bool:
        # the id must be echoed exactly or the server drops us instantly
        return await self._send("keep_alive", {"keepAliveId": int(keep_alive_id)})

    async def pong(self, ping_id: int) -> bool:
        return await self._send("pong", {"id": int(ping_id)})

    async def request_stats(self) -> bool:
        return await self._send("client_command", {"actionId": "request_stats"})

    async def chunk_batch_received(self, chunks_per_tick: int = 5) -> bool:
        return await self._send("chunk_batch_received", {"chunksPerTick": int(chunks_per_tick)})

    async def resource_pack_response(self, uuid: str, result: str | int) -> bool:
        value = PACK_RESULTS[result] if isinstance(result, str) else int(result)
        if value not in set(PACK_RESULTS.values()):
            self.errors.append(f"invalid resource pack result {result!r}")
            return False
        return await self._send("resource_pack_receive", {"uuid": uuid, "result": value})

    async def custom_payload(self, channel: str, data: bytes) -> bool:
        """Raw plugin channel: the mod-adaptation escape hatch."""
        return await self._send("custom_payload", {"channel": channel, "data": bytes(data)})

    async def spectate(self, target: Any) -> bool:
        return await self._send("spectate", {"target": _uuid_of(target)})

    async def set_difficulty(self, difficulty: str) -> bool:
        return await self._send("set_difficulty", {"newDifficulty": difficulty})

    async def lock_difficulty(self, locked: bool) -> bool:
        return await self._send("lock_difficulty", {"locked": bool(locked)})

    async def select_trade(self, slot: int) -> bool:
        return await self._send("select_trade", {"slot": int(slot)})

    async def enchant(self, level: int, window: int | None = None) -> bool:
        return await self._send("enchant_item", {"windowId": 0 if window is None else int(window),
                                                 "enchantment": int(level)})

    async def set_beacon(self, primary: int | None = None, secondary: int | None = None) -> bool:
        return await self._send("set_beacon_effect", {"primary_effect": primary,
                                                      "secondary_effect": secondary})

    async def open_advancement_tab(self, tab_id: str) -> bool:
        return await self._send("advancement_tab", {"action": 0, "tabId": tab_id})

    async def generate_structure(self, pos: Any, name: str, *, levels: int = 1,
                                keep_jigsaws: bool = False) -> bool:
        return await self._send("generate_structure", {"location": _pos(pos), "name": name,
                                                       "levels": int(levels),
                                                       "keepJigsaws": bool(keep_jigsaws)})

    def summary(self) -> dict:
        return {
            "name": self.name,
            "entityId": self.entity_id,
            "position": [round(v, 3) for v in self.position],
            "velocity": [round(v, 3) for v in self.velocity],
            "yaw": round(self.yaw, 2), "pitch": round(self.pitch, 2),
            "onGround": self.on_ground,
            "flying": self.flying, "sneaking": self.sneaking, "sprinting": self.sprinting,
            "gameMode": self.game_mode, "health": self.health, "food": self.food,
            "held": self.inventory.held if self.inventory is not None else None,
            "ticks": self.tick_count, "sent": self._sent,
        }


# --------------------------------------------------------------------------
# argument helpers
# --------------------------------------------------------------------------

_RELATIVE_BITS = (("x", 1), ("y", 2), ("z", 4), ("yaw", 8), ("pitch", 16))


def _flag_names(flags: Any) -> set[str]:
    """Normalise a ``bitflags`` value from the decoder into a set of names."""
    if isinstance(flags, dict):
        return {name for name, on in flags.items() if on}
    if isinstance(flags, int):
        return {name for name, bit in _RELATIVE_BITS if flags & bit}
    if flags is None:
        return set()
    return {str(item) for item in flags}


def _hand(hand: str | int) -> int:
    if isinstance(hand, str):
        return {"main": 0, "off": 1, "offhand": 1}.get(hand.lower(), 0)
    return int(hand) & 0xFF


def _entity_id(target: Any) -> int:
    if isinstance(target, int):
        return target
    if isinstance(target, dict):
        return int(target.get("entityId") or target.get("id") or 0)
    return int(getattr(target, "id", getattr(target, "entityId", 0)))


def _uuid_of(target: Any) -> str:
    if isinstance(target, str):
        return target
    if isinstance(target, dict):
        return str(target.get("uuid") or target.get("UUID"))
    value = getattr(target, "uuid", None)
    if value is None:
        raise TypeError(f"no uuid on {target!r}")
    return str(value)


def _target_point(value: Any) -> tuple[float, float, float]:
    """Centre of a block, an entity, or a bare point."""
    if isinstance(value, dict):
        if "x" in value and "y" in value and "z" in value:
            x, y, z = float(value["x"]), float(value["y"]), float(value["z"])
            if all(float(v).is_integer() for v in (x, y, z)):
                return (x + 0.5, y + 0.5, z + 0.5)  # looks like a block position
            return (x, y, z)
    if hasattr(value, "position"):
        return tuple(float(v) for v in value.position)  # type: ignore[return-value]
    if isinstance(value, (tuple, list)) and len(value) == 3:
        return (float(value[0]), float(value[1]), float(value[2]))
    raise TypeError(f"cannot read a point out of {value!r}")
