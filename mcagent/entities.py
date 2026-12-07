"""Client-side entity table: what the world sees besides blocks.

1.21.1 sends every metadata entry with its own serializer id, so metadata is
self-describing on the wire (``key``, ``type``, ``value``) and no per-class
layout table is needed to read it.  The indices shared by all entities are
interpreted -- ``Entity`` defines them in this order:

    0 byte flags, 1 int air supply, 2 optional component custom name,
    3 boolean name visible, 4 pose, 5 int ticks frozen

Everything else stays addressable through :attr:`Entity.metadata` by index.

Health is asymmetric.  ``update_health`` is only sent about *our own* player, and
it is the authoritative current-health source.  ``entity_update_attributes``
carries per-entity attribute base values, but vanilla only syncs attributes that
deviate from their registry default, so a mob's ``generic.max_health`` may be
missing (a cow, for instance, sends only ``generic.movement_speed`` 0.25).  Other
entities' *current* health is simply not on the wire in vanilla.
"""

from __future__ import annotations

from dataclasses import dataclass, field

ENTITY_FLAGS = {
    "on_fire": 0x01,
    "crouching": 0x02,
    "sprinting": 0x08,
    "in_water": 0x10,
    "in_lava": 0x20,
    "flying": 0x40,
}

# Mojang stores movement in blocks/tick for rel-move packets as 1/4096 blocks
RELATIVE_UNIT = 4096.0
# velocity packets send 1/8000 blocks per tick
VELOCITY_UNIT = 8000.0
ROTATION_UNIT = 256.0 / 360.0


@dataclass
class Entity:
    id: int
    type_id: int
    uuid: str | None = None
    x: float = 0.0
    y: float = 0.0
    z: float = 0.0
    yaw: float = 0.0
    pitch: float = 0.0
    head_yaw: float = 0.0
    on_ground: bool = False
    velocity: tuple[float, float, float] = (0.0, 0.0, 0.0)
    metadata: dict[int, tuple[str, object]] = field(default_factory=dict)
    attributes: dict[str, float] = field(default_factory=dict)
    attribute_modifiers: dict[str, list[dict]] = field(default_factory=dict)
    equipment: dict[str, dict] = field(default_factory=dict)
    effects: list[dict] = field(default_factory=list)
    object_data: int = 0
    player: bool = False
    player_name: str | None = None
    passengers: list[int] = field(default_factory=list)
    vehicle: int | None = None
    xp_count: int = 0
    #: current health, only known for our own player (``update_health``)
    health_value: float | None = None
    food: float | None = None
    saturation: float | None = None
    #: hitbox, which 1.21.1 does not sync per entity type
    size: tuple[float, float] = (0.6, 1.8)

    @property
    def position(self) -> tuple[float, float, float]:
        return (self.x, self.y, self.z)

    def distance(self, other) -> float:
        ox, oy, oz = _unpack(other)
        return ((self.x - ox) ** 2 + (self.y - oy) ** 2 + (self.z - oz) ** 2) ** 0.5

    def distance_xz(self, other) -> float:
        ox, oz = _unpack(other)[0], _unpack(other)[2]
        return ((self.x - ox) ** 2 + (self.z - oz) ** 2) ** 0.5

    def flag(self, name: str) -> bool:
        bit = ENTITY_FLAGS.get(name)
        return bool(bit and int(self.metadata.get(0, ("byte", 0))[1]) & bit)

    @property
    def custom_name(self) -> str | None:
        entry = self.metadata.get(2)
        if not entry or entry[1] in (None, ""):
            return None
        return _plain_text(entry[1])

    @property
    def pose(self) -> int:
        return int(self.metadata.get(4, ("pose", 0))[1] or 0)

    @property
    def scale(self) -> float:
        return float(self.attributes.get("generic.scale", 1.0)) or 1.0

    @property
    def health(self) -> float | None:
        if self.health_value is not None:
            return self.health_value
        return self.attributes.get("generic.health")

    @property
    def max_health(self) -> float | None:
        return self.attributes.get("generic.max_health")

    @property
    def width(self) -> float:
        return self.size[0] * self.scale

    @property
    def height(self) -> float:
        return self.size[1] * self.scale


def _unpack(target) -> tuple[float, float, float]:
    if isinstance(target, Entity):
        return target.position
    if isinstance(target, dict):
        return (float(target.get("x", 0)), float(target.get("y", 0)), float(target.get("z", 0)))
    values = tuple(target)
    if len(values) == 2:
        return (float(values[0]), 0.0, float(values[1]))
    return (float(values[0]), float(values[1]), float(values[2]))


def _plain_text(component) -> str:
    """Flatten a chat component (NBT or JSON) to text."""
    if isinstance(component, str):
        return component
    if isinstance(component, (int, float)):
        return str(component)
    if isinstance(component, list):
        return "".join(_plain_text(c) for c in component)
    if isinstance(component, dict):
        out = str(component.get("text") or "")
        for extra in component.get("extra") or ():
            out += _plain_text(extra)
        return out
    return ""


class EntityManager:
    """Live table of every entity the server has told us about."""

    def __init__(self, types: dict[int, str] | None = None):
        self.entities: dict[int, Entity] = {}
        #: entity type id -> name; 1.21.1 never sends this registry, so it is
        #: filled from mcagent/data/pc/<version>/entity_types.json when present
        self.types: dict[int, str] = dict(types or {})
        self.self_id: int | None = None

    # -- inbound -----------------------------------------------------------
    def on_spawn(self, data: dict, entity_id: int | None = None) -> Entity:
        ident = int(entity_id if entity_id is not None else data.get("entityId", -1))
        entity = self.entities.get(ident) or Entity(id=ident, type_id=0)
        entity.id = ident
        entity.uuid = data.get("objectUUID") or entity.uuid
        entity.type_id = int(data.get("type") or 0)
        entity.x = float(data.get("x", entity.x))
        entity.y = float(data.get("y", entity.y))
        entity.z = float(data.get("z", entity.z))
        entity.pitch = _angle(data.get("pitch", 0))
        entity.yaw = _angle(data.get("yaw", 0))
        entity.head_yaw = entity.yaw
        entity.object_data = int(data.get("objectData") or 0)
        velocity = data.get("velocity")
        if isinstance(velocity, dict):
            entity.velocity = tuple(_velocity(v) for v in
                                    (velocity.get("x"), velocity.get("y"), velocity.get("z")))
        self.entities[ident] = entity
        return entity

    def on_spawn_experience_orb(self, data: dict) -> Entity:
        ident = int(data.get("entityId", -1))
        entity = self.entities.setdefault(ident, Entity(id=ident, type_id=-2))
        entity.x, entity.y, entity.z = (float(data.get(k, 0)) for k in ("x", "y", "z"))
        entity.xp_count = int(data.get("count") or 0)
        return entity

    def on_move(self, data: dict, dx: float = 0.0, dy: float = 0.0, dz: float = 0.0,
                yaw: float | None = None, pitch: float | None = None,
                on_ground: bool | None = None) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        entity.x += _relative(dx)
        entity.y += _relative(dy)
        entity.z += _relative(dz)
        if yaw is not None:
            entity.yaw = _angle(yaw)
        if pitch is not None:
            entity.pitch = _angle(pitch)
        if on_ground is not None:
            entity.on_ground = bool(on_ground)

    def on_teleport(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        entity.x, entity.y, entity.z = (float(data.get(k, 0)) for k in ("x", "y", "z"))
        entity.yaw = _angle(data.get("yaw", 0))
        entity.pitch = _angle(data.get("pitch", 0))
        entity.on_ground = bool(data.get("onGround"))

    def on_head_rotation(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is not None:
            entity.head_yaw = _angle(data.get("headYaw", 0))

    def on_velocity(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        velocity = data.get("velocity")
        if entity is None or not isinstance(velocity, dict):
            return
        entity.velocity = tuple(_velocity(velocity.get(k, 0)) for k in ("x", "y", "z"))

    def on_destroy(self, data: dict) -> None:
        for ident in data.get("entityIds") or ():
            self.entities.pop(int(ident), None)

    def on_metadata(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        for entry in data.get("metadata") or ():
            if not isinstance(entry, dict) or "key" not in entry:
                continue
            entity.metadata[int(entry["key"])] = (str(entry.get("type")), entry.get("value"))

    def on_equipment(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        for entry in data.get("equipments") or ():
            if not isinstance(entry, dict):
                continue
            slot = _EQUIPMENT_SLOTS.get(int(entry.get("slot", -1)) >> 1)
            if slot:
                entity.equipment[slot] = entry.get("item") or {}

    def on_attributes(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        for prop in data.get("properties") or ():
            if not isinstance(prop, dict):
                continue
            ident = prop.get("key", prop.get("property", prop.get("id")))
            if isinstance(ident, str):
                name = ident
            elif ident is None:
                continue
            else:
                name = _ATTRIBUTE_IDS.get(int(ident), f"attribute#{int(ident)}")
            entity.attributes[name] = float(prop.get("value") or 0.0)
            entity.attribute_modifiers[name] = [
                {"uuid": str(m.get("uuid")), "amount": float(m.get("amount") or 0.0),
                 "operation": int(m.get("operation") or 0)}
                for m in prop.get("modifiers") or () if isinstance(m, dict)
            ]

    def on_health(self, data: dict) -> None:
        """``update_health`` -- 1.21.1 sends it without an entity id: it is us."""
        entity = self.entities.get(self.self_id) if self.self_id is not None else None
        if entity is None:
            return
        entity.health_value = float(data.get("health") or 0.0)
        entity.food = float(data.get("food") or 0.0)
        entity.saturation = float(data.get("foodSaturation") or 0.0)

    def on_effect(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        entity.effects.append({
            "effect": int(data.get("effectId") or 0),
            "amplifier": int(data.get("amplifier") or 0),
            "duration": int(data.get("duration") or 0),
            "flags": int(data.get("flags") or 0),
        })

    def on_remove_effect(self, data: dict) -> None:
        entity = self.entities.get(int(data.get("entityId", -1)))
        if entity is None:
            return
        ident = int(data.get("effectId") or 0)
        entity.effects = [e for e in entity.effects if e["effect"] != ident]

    def on_set_passengers(self, data: dict) -> None:
        holder = int(data.get("entityId", -1))
        riders = [int(v) for v in data.get("passengers") or ()]
        entity = self.entities.get(holder)
        if entity is not None:
            entity.passengers = riders
        for rider_id in riders:
            rider = self.entities.get(rider_id)
            if rider is not None:
                rider.vehicle = holder
        for rider_id, rider in list(self.entities.items()):
            if rider.vehicle == holder and rider_id not in riders:
                rider.vehicle = None

    def on_attach(self, data: dict) -> None:
        rider = self.entities.get(int(data.get("entityId", -1)))
        vehicle_id = int(data.get("vehicleId", -1))
        if rider is not None:
            rider.vehicle = vehicle_id
            vehicle = self.entities.get(vehicle_id)
            if vehicle is not None and rider.id not in vehicle.passengers:
                vehicle.passengers.append(rider.id)

    def on_player_info(self, action: str, data: dict) -> None:
        """player_info actions: update_game_mode, update_listed, remove_player..."""
        ident = _uuid_of(data)
        if action == "remove_player":
            for entity in [e for e in self.entities.values() if e.uuid == ident]:
                self.entities.pop(entity.id, None)
            return
        entity = next((e for e in self.entities.values() if e.uuid == ident), None)
        if entity is None:
            return
        entity.player = True
        if action == "update_player":
            profile = data.get("profile") or {}
            entity.player_name = profile.get("name") or entity.player_name
        if action == "update_listed":
            entity.player_name = (data.get("displayName") or entity.player_name)

    def mark_self(self, entity_id: int, uuid: str | None = None) -> None:
        self.self_id = entity_id
        entity = self.entities.setdefault(entity_id, Entity(id=entity_id, type_id=-1))
        entity.player = True
        if uuid:
            entity.uuid = uuid

    def reset(self, keep_id: int | None = None) -> None:
        """Drop every entity, keeping only ourselves if we know who that is.

        A respawn into another dimension invalidates the whole tracker: the
        server reuses ids and sends a fresh set of spawns.
        """
        keep = self.entities.get(keep_id) if keep_id is not None else None
        self.entities.clear()
        if keep is not None:
            self.entities[keep.id] = keep

    # -- queries -----------------------------------------------------------
    def get(self, entity_id: int) -> Entity | None:
        return self.entities.get(int(entity_id))

    def players(self) -> list[Entity]:
        return [e for e in self.entities.values() if e.player]

    def mobs(self) -> list[Entity]:
        return [e for e in self.entities.values() if not e.player and e.type_id >= 0]

    def nearby(self, origin, radius: float, kinds: list[str] | None = None) -> list[Entity]:
        out = []
        for entity in self.entities.values():
            if entity.id == self.self_id:
                continue
            if entity.distance(origin) > radius:
                continue
            if kinds and self.type_name(entity) not in kinds:
                continue
            out.append(entity)
        out.sort(key=lambda e: e.distance(origin))
        return out

    def type_name(self, entity: Entity) -> str:
        if entity.player:
            return entity.player_name or "player"
        return self.types.get(entity.type_id, f"entity#{entity.type_id}")

    def summary(self, origin, radius: float = 32) -> list[dict]:
        out = []
        for entity in self.nearby(origin, radius):
            out.append({
                "id": entity.id,
                "type": self.type_name(entity),
                "name": entity.custom_name or entity.player_name,
                "distance": round(entity.distance(origin), 2),
                "position": [round(v, 2) for v in entity.position],
                "health": entity.health,
            })
        return out


# ``entity_equipment`` packs the slot as ``(vanilla slot << 1) | 1``
_EQUIPMENT_SLOTS = {0: "main_hand", 1: "off_hand", 2: "boots", 3: "leggings",
                    4: "chestplate", 5: "helmet", 6: "body", 7: "saddle"}

# ``entity_update_attributes`` numbers attributes by index into the static
# ``minecraft:attribute`` registry, which in 1.21.1 is alphabetical by the part of
# the id after ``minecraft:`` -- the same order ``attributes.json`` uses, so the
# protocol mapper agrees with it.  Confirmed live: each of the 25 attributes a
# player carries was set to a unique in-range value over RCON and read back from
# the packet, and every decoded name matched the attribute that was set.
# minecraft-data maps the ids already, so this table is only the fallback for a
# schema whose mapper is missing or for a version that ships raw ints.
_ATTRIBUTE_IDS = {
    0: "generic.armor",
    1: "generic.armor_toughness",
    2: "generic.attack_damage",
    3: "generic.attack_knockback",
    4: "generic.attack_speed",
    5: "player.block_break_speed",
    6: "player.block_interaction_range",
    7: "generic.burning_time",
    8: "generic.explosion_knockback_resistance",
    9: "player.entity_interaction_range",
    10: "generic.fall_damage_multiplier",
    11: "generic.flying_speed",
    12: "generic.follow_range",
    13: "generic.gravity",
    14: "generic.jump_strength",
    15: "generic.knockback_resistance",
    16: "generic.luck",
    17: "generic.max_absorption",
    18: "generic.max_health",
    19: "player.mining_efficiency",
    20: "generic.movement_efficiency",
    21: "generic.movement_speed",
    22: "generic.oxygen_bonus",
    23: "generic.safe_fall_distance",
    24: "generic.scale",
    25: "player.sneaking_speed",
    26: "zombie.spawn_reinforcements",
    27: "generic.step_height",
    28: "player.submerged_mining_speed",
    29: "player.sweeping_damage_ratio",
    30: "generic.water_movement_efficiency",
}


def _angle(raw) -> float:
    """Protocol byte rotation -> degrees."""
    try:
        return float(raw) / ROTATION_UNIT
    except (TypeError, ValueError):
        return 0.0


def _relative(raw) -> float:
    try:
        return int(raw) / RELATIVE_UNIT
    except (TypeError, ValueError):
        return 0.0


def _velocity(raw) -> float:
    try:
        return int(raw) / VELOCITY_UNIT
    except (TypeError, ValueError):
        return 0.0


def _uuid_of(data: dict) -> str | None:
    if not isinstance(data, dict):
        return None
    for key in ("uuid", "playerUuid", "entityId"):
        value = data.get(key)
        if isinstance(value, str):
            return value
    profile = data.get("profile")
    if isinstance(profile, dict) and isinstance(profile.get("uuid"), str):
        return profile["uuid"]
    return None
