"""Client-side world model: chunk store, block queries, server registries.

Coordinate conventions worth remembering (all verified against a live vanilla
1.21.1 server, see ``docs/protocol-notes.md``):

* ``map_chunk.chunkCoordinates`` / ``multi_block_change.chunkCoordinates`` use
  the **absolute section position**: ``x = worldX >> 4``, ``z = worldZ >> 4``,
  ``y = worldY >> 4`` -- so ``y`` is *not* relative to the dimension's bottom.
* Inside a section the block container is indexed ``y << 8 | z << 4 | x``.
* The packed ``multi_block_change`` record is the mirror image,
  ``blockStateId << 12 | x << 8 | z << 4 | y`` -- x and y swap places.
* Heightmap columns are indexed ``(z & 15) << 4 | (x & 15)`` and hold
  ``topY - min_y + 1``, so 0 means "no blocking block in this column".
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from .blocks import BlockRegistry
from .chunk import (BIOME_VOLUME, ChunkColumn, decode_heightmap, heightmap_bits,
                    parse_chunk_data)
from ..protocol.buffer import ProtocolError, Reader

SECTION_HEIGHT = 16
LIGHT_ARRAY_BYTES = 2048  # 16*16*16 nibbles

# mask key, mask of the sections that arrived, arrays, empty-section mask
_LIGHT_KEYS = (("sky", "skyLightMask", "skyLight", "emptySkyLightMask"),
               ("block", "blockLightMask", "blockLight", "emptyBlockLightMask"))


@dataclass
class Vec3:
    x: float = 0.0
    y: float = 0.0
    z: float = 0.0

    def __add__(self, o):
        return Vec3(self.x + o[0], self.y + o[1], self.z + o[2])

    def __iter__(self):
        return iter((self.x, self.y, self.z))

    def dist(self, o) -> float:
        return math.sqrt((self.x - o[0]) ** 2 + (self.y - o[1]) ** 2 + (self.z - o[2]) ** 2)

    def dist_xz(self, o) -> float:
        return math.hypot(self.x - o[0], self.z - o[2])


def as_vec(value) -> Vec3:
    """Coerce a tuple, mapping, entity or Vec3 into a :class:`Vec3`.

    The rest of the package works in plain tuples, so every public World query
    accepts one and converts here.
    """
    if isinstance(value, Vec3):
        return value
    if isinstance(value, dict):
        return Vec3(float(value.get("x", 0.0)), float(value.get("y", 0.0)),
                    float(value.get("z", 0.0)))
    position = getattr(value, "position", None)
    if position is not None:
        return as_vec(position)
    x, y, z = value
    return Vec3(float(x), float(y), float(z))


class Registries:
    """The dynamic registries a 1.20.5+ server ships during configuration.

    Biome and dimension-type ids on the wire are indices into these lists -- the
    network id is the position inside ``entries``, so the packet order is the
    mapping.  Item and entity-type ids are *not* here: those registries are
    static in 1.21.1 and come from the vendored data files instead.
    """

    def __init__(self):
        self.by_id: dict[str, dict[int, str]] = {}
        self.entries: dict[str, dict[int, dict]] = {}

    def add_registry_data(self, data: dict) -> None:
        name = _strip_ns(str(data.get("id") or data.get("registryId") or ""))
        if not name:
            return
        payload = data.get("entries")
        if payload is None:  # 1.21.2+ nests the list under registryEntries
            for nested in data.get("registryEntries") or ():
                self.add_registry_data(nested)
            return
        ids: dict[int, str] = {}
        raw: dict[int, dict] = {}
        for order, entry in enumerate(payload):
            if not isinstance(entry, dict):
                continue
            # 1.20.5-1.21.1: {"key": name, "value": nbt}; later: {"id", "element"}
            ident = _strip_ns(str(entry.get("key") or entry.get("id") or ""))
            value = entry.get("value", entry.get("element"))
            ids[order] = ident
            raw[order] = value if isinstance(value, dict) else {}
        self.by_id[name] = ids
        self.entries[name] = raw

    def name(self, registry: str, index: int) -> str:
        return self.by_id.get(registry, {}).get(index, f"{registry}#{index}")

    def biome(self, index: int) -> str:
        return self.name("worldgen/biome", index)

    def dimension_type(self, index: int) -> dict:
        return self.entries.get("dimension_type", {}).get(index) or {}

    def entity_type(self, index: int) -> str:
        return self.name("entity_type", index)


def _strip_ns(name: str) -> str:
    return name.split(":", 1)[1] if ":" in name else name


@dataclass
class Dimension:
    name: str = "minecraft:overworld"
    min_y: int = -64
    height: int = 384
    logical_height: int = 320
    has_skylight: bool = True

    @property
    def max_y(self) -> int:
        return self.min_y + self.height

    @property
    def sections(self) -> int:
        return self.height // SECTION_HEIGHT


class World:
    """Chunk columns plus live block updates, addressable in world coordinates."""

    def __init__(self, blocks: BlockRegistry | None = None,
                 registries: Registries | None = None):
        self.blocks = blocks or BlockRegistry()
        self.registries = registries or Registries()
        self.dimension = Dimension()
        self.chunks: dict[tuple[int, int], ChunkColumn] = {}
        self.tracker = ChunkTracker()
        self.heightmaps: dict[tuple[int, int], dict[str, list[int]]] = {}
        self.block_entities: dict[tuple[int, int, int], dict] = {}
        self.light: dict[tuple[int, int], dict] = {}
        self.view_center: tuple[int, int] | None = None
        # last errors, newest last, capped so a broken server cannot grow this
        self.errors: list[str] = []

    # -- sizing ------------------------------------------------------------
    def configure(self, world_state: dict, dimension_type: dict | None = None) -> None:
        """Take the dimension's vertical extent from the registry payload.

        ``SpawnInfo`` only names the dimension and its seed; min_y/height live in
        the ``dimension_type`` registry entry the server shipped during
        configuration.
        """
        self.dimension.name = _strip_ns(str(world_state.get("name") or self.dimension.name))
        if dimension_type:
            dim = self.dimension
            dim.min_y = _as_int(dimension_type.get("min_y"), dim.min_y)
            dim.height = _as_int(dimension_type.get("height"), dim.height)
            dim.logical_height = _as_int(dimension_type.get("logical_height"), dim.logical_height)
            dim.has_skylight = bool(dimension_type.get("has_skylight", dim.has_skylight))

    @property
    def min_y(self) -> int:
        return self.dimension.min_y

    @property
    def max_y(self) -> int:
        return self.dimension.max_y

    def in_range(self, y: int) -> bool:
        return self.min_y <= y < self.max_y

    def _error(self, message: str) -> None:
        self.errors.append(message)
        del self.errors[:-16]

    # -- inbound packets ---------------------------------------------------
    def on_map_chunk(self, data: dict) -> tuple[int, int] | None:
        cx, cz = int(data.get("x") or 0), int(data.get("z") or 0)
        old = self.chunks.get((cx, cz))
        try:
            sections = parse_chunk_data(data.get("chunkData") or b"", self.dimension.sections)
        except ProtocolError as exc:
            # keep the previous copy rather than dropping a loaded chunk
            sections = old.sections if old is not None else []
            self._error(f"map_chunk {cx},{cz}: {exc}")
        column = ChunkColumn(cx, cz, sections)
        column.heightmaps = _decode_heightmaps(data.get("heightmaps"), self.dimension)
        self.chunks[(cx, cz)] = column
        self.heightmaps[(cx, cz)] = column.heightmaps
        self._replace_block_entities(cx, cz, data.get("blockEntities"))
        self.light[(cx, cz)] = decode_light(data)
        self.tracker.add(cx, cz)
        return cx, cz

    def _replace_block_entities(self, cx: int, cz: int, entries) -> None:
        for key in [k for k in self.block_entities if (k[0] >> 4, k[2] >> 4) == (cx, cz)]:
            self.block_entities.pop(key)
        for ent in entries or ():
            if not isinstance(ent, dict):
                continue
            pos = (cx * 16 + int(ent.get("x") or 0), int(ent.get("y") or 0),
                   cz * 16 + int(ent.get("z") or 0))
            self.block_entities[pos] = ent

    def on_block_change(self, data: dict) -> None:
        loc = data.get("location")
        if not isinstance(loc, dict):
            return
        self.set_state(int(loc["x"]), int(loc["y"]), int(loc["z"]), int(data.get("type") or 0))

    def on_multi_block_change(self, data: dict) -> None:
        """Apply a batched per-section block update (packet 0x49).

        ``chunkCoordinates`` is the absolute section position and every record
        packs state id, section-local x, z and y into one varint.
        """
        origin = data.get("chunkCoordinates")
        if not isinstance(origin, dict):
            return
        cx, cz = int(origin.get("x") or 0), int(origin.get("z") or 0)
        base_y = int(origin.get("y") or 0) << 4
        column = self.chunks.get((cx, cz))
        if column is None:
            return
        records = data.get("records")
        if isinstance(records, (bytes, bytearray)):
            records = _read_records(Reader(bytes(records)))
        for value in records or ():
            record = int(value)
            column.set_state((record >> 8) & 0xF, base_y + (record & 0xF), (record >> 4) & 0xF,
                             self.min_y, record >> 12)

    def on_unload_chunk(self, data: dict) -> None:
        key = (int(data.get("chunkX") or 0), int(data.get("chunkZ") or 0))
        self.chunks.pop(key, None)
        self.heightmaps.pop(key, None)
        self.light.pop(key, None)
        for pos in [p for p in self.block_entities if (p[0] >> 4, p[2] >> 4) == key]:
            self.block_entities.pop(pos)
        self.tracker.remove(*key)

    def on_chunk_biomes(self, data: dict) -> None:
        """Biome-only updates for chunks whose blocks are not tracked.

        The payload carries no section indices, so the arrays are only usable
        when they line up with a column we already hold: one 4x4x4 container
        per section, bottom section first.
        """
        for entry in data.get("biomes") or ():
            if not isinstance(entry, dict):
                continue
            pos = entry.get("position") or {}
            column = self.chunks.get((int(pos.get("x") or 0), int(pos.get("z") or 0)))
            payload = entry.get("data") or b""
            if column is None or not payload:
                continue
            r = Reader(bytes(payload))
            count = self.dimension.sections * (BIOME_VOLUME)
            try:
                values = [r.varint() for _ in range(count)]
            except ProtocolError:
                continue  # fewer sections than the full column: nothing to key on
            for i in range(self.dimension.sections):
                block = column.sections[i].biomes
                if block.kind == "single" and block.value == values[i * BIOME_VOLUME]:
                    continue
                for local in range(BIOME_VOLUME):
                    value = values[i * BIOME_VOLUME + local]
                    lx = (local & 3) * 4
                    lz = ((local >> 2) & 3) * 4
                    ly = (local >> 4) * 4
                    column.set_biome(lx, self.min_y + i * 16 + ly, lz, self.min_y, value)

    def on_light_update(self, data: dict) -> None:
        key = (int(data.get("chunkX") or 0), int(data.get("chunkZ") or 0))
        merged = self.light.get(key, {"sky": {}, "block": {}})
        fresh = decode_light(data)
        for kind in ("sky", "block"):
            merged[kind].update(fresh[kind])
        self.light[key] = merged

    def on_view_position(self, chunk_x: int, chunk_z: int) -> None:
        self.view_center = (int(chunk_x), int(chunk_z))

    # -- queries -----------------------------------------------------------
    def column(self, cx: int, cz: int) -> ChunkColumn | None:
        return self.chunks.get((cx, cz))

    def is_loaded(self, x: int, z: int) -> bool:
        return (x >> 4, z >> 4) in self.chunks

    def get_state(self, x: int, y: int, z: int) -> int:
        column = self.chunks.get((x >> 4, z >> 4))
        if column is None:
            return -1  # unknown, distinct from air
        return column.state_id(x & 15, y, z & 15, self.min_y)

    def get_block(self, x: int, y: int, z: int) -> str:
        state = self.get_state(x, y, z)
        return "unknown" if state < 0 else self.blocks.name(state)

    def block_properties(self, x: int, y: int, z: int) -> dict[str, str]:
        state = self.get_state(x, y, z)
        return {} if state < 0 else self.blocks.properties(state)

    def block_info(self, x: int, y: int, z: int):
        state = self.get_state(x, y, z)
        return None if state < 0 else self.blocks.info(state)

    def is_solid(self, x: int, y: int, z: int) -> bool:
        state = self.get_state(x, y, z)
        if state < 0:
            return True  # unloaded counts as solid so pathfinding avoids the void
        return self.blocks.is_solid_state(state)

    def get_biome(self, x: int, y: int, z: int) -> str:
        column = self.chunks.get((x >> 4, z >> 4))
        if column is None:
            return "unknown"
        return self.registries.biome(column.biome(x & 15, y, z & 15, self.min_y))

    def set_state(self, x: int, y: int, z: int, state: int) -> bool:
        column = self.chunks.get((x >> 4, z >> 4))
        if column is None:
            return False
        return column.set_state(x & 15, y, z & 15, self.min_y, state)

    def set_block(self, x: int, y: int, z: int, name: str, **props: str) -> bool:
        return self.set_state(x, y, z, self.blocks.state(name, **props))

    def surface_y(self, x: int, z: int) -> int:
        """Top of the motion-blocking column, from the heightmap if loaded.

        The server's MOTION_BLOCKING map ignores replaceable plants, which is
        what an agent wants to stand on; the fallback scan uses collision so
        both paths agree.
        """
        tables = self.heightmaps.get((x >> 4, z >> 4)) or {}
        table = tables.get("MOTION_BLOCKING") or tables.get("WORLD_SURFACE")
        if table:
            index = (z & 15) << 4 | (x & 15)
            if 0 <= index < len(table) and table[index] > 0:
                return self.min_y + table[index] - 1
        for y in range(self.max_y - 1, self.min_y - 1, -1):
            state = self.get_state(x, y, z)
            if state < 0:
                return self.min_y  # column not loaded
            if self.blocks.is_solid_state(state):
                return y
        return self.min_y

    def sky_light(self, x: int, y: int, z: int) -> int:
        entry = self.light.get((x >> 4, z >> 4)) or {}
        section = (entry.get("sky") or {}).get((y - self.min_y) >> 4)
        if not section:
            return -1
        index = ChunkColumn.index(x & 15, (y - self.min_y) & 15, z & 15)
        nibble = section[index >> 1]
        return nibble >> 4 if index & 1 else nibble & 0xF

    def block_light(self, x: int, y: int, z: int) -> int:
        entry = self.light.get((x >> 4, z >> 4)) or {}
        section = (entry.get("block") or {}).get((y - self.min_y) >> 4)
        if not section:
            return -1
        index = ChunkColumn.index(x & 15, (y - self.min_y) & 15, z & 15)
        nibble = section[index >> 1]
        return nibble >> 4 if index & 1 else nibble & 0xF

    def scan(self, center, radius: int, accept) -> list[tuple[Vec3, int]]:
        """Every block within ``radius`` for which ``accept(name, state)`` holds."""
        center = as_vec(center)
        found: list[tuple[Vec3, int]] = []
        cx0 = int(math.floor(center.x - radius)) >> 4
        cx1 = int(math.floor(center.x + radius)) >> 4
        cz0 = int(math.floor(center.z - radius)) >> 4
        cz1 = int(math.floor(center.z + radius)) >> 4
        r2 = radius * radius
        y0, y1 = center.y - radius, center.y + radius
        for cx in range(cx0, cx1 + 1):
            for cz in range(cz0, cz1 + 1):
                column = self.chunks.get((cx, cz))
                if column is None:
                    continue
                for sx, sy, sz, state in column.non_air_indices(self.min_y):
                    if not y0 <= sy <= y1:
                        continue
                    wx, wz = cx * 16 + sx, cz * 16 + sz
                    dx, dz = wx - center.x, wz - center.z
                    dy = sy - center.y
                    if dx * dx + dy * dy + dz * dz > r2:
                        continue
                    if accept(self.blocks.name(state), state):
                        found.append((Vec3(wx, sy, wz), state))
        return found

    def find_blocks(self, name: str, near, radius: int = 16, limit: int = 64) -> list[Vec3]:
        """Nearest blocks called ``name`` within a cube around ``near``."""
        target = _strip_ns(name)
        cx, cz, cy = (float(near[0]), float(near[1]), float(near[2])) \
            if not isinstance(near, Vec3) else (near.x, near.y, near.z)
        found = self.scan(Vec3(cx, cy, cz), radius, lambda n, s: n == target)
        found.sort(key=lambda ps: (ps[0].x - cx) ** 2 + (ps[0].y - cy) ** 2
                   + (ps[0].z - cz) ** 2)
        return [pos for pos, _ in found[:limit]]

    def find_block(self, name: str, near, radius: int = 16) -> Vec3 | None:
        hits = self.find_blocks(name, near, radius, 1)
        return hits[0] if hits else None

    def nearby_summary(self, center, radius: int = 6, limit: int = 12) -> list[dict]:
        counts: dict[str, int] = {}
        for _, state in self.scan(as_vec(center), radius, lambda n, s: n != "air"):
            name = self.blocks.name(state)
            counts[name] = counts.get(name, 0) + 1
        ranked = sorted(counts.items(), key=lambda kv: -kv[1])[:limit]
        return [{"name": n, "count": c} for n, c in ranked]

    def loaded_chunk_count(self) -> int:
        return len(self.chunks)


class ChunkTracker:
    """The scrolling set of chunks around the player (1.20.2+ tracking)."""

    def __init__(self):
        self.added: set[tuple[int, int]] = set()
        self.removed: set[tuple[int, int]] = set()

    def add(self, cx: int, cz: int) -> None:
        self.added.add((cx, cz))
        self.removed.discard((cx, cz))

    def remove(self, cx: int, cz: int) -> None:
        if (cx, cz) in self.added:
            self.added.discard((cx, cz))
            self.removed.add((cx, cz))


def _as_int(value, fallback: int) -> int:
    try:
        return int(value)
    except (TypeError, ValueError):
        return fallback


def _decode_heightmaps(payload, dimension: Dimension) -> dict[str, list[int]]:
    """NBT long arrays -> 256 per-column heights.

    minecraft-data types this field as a bare NBT compound; a live 1.21.1
    server sends one ``LIST/LONG`` per map with ``ceil(log2(height + 1))`` bits
    per column, ``(z & 15) << 4 | (x & 15)`` ordered.
    """
    if not isinstance(payload, dict):
        return {}
    bits = heightmap_bits(dimension.height)
    out: dict[str, list[int]] = {}
    for key, longs in payload.items():
        if isinstance(longs, dict):  # {"type": 12, "value": [...]}
            longs = longs.get("value")
        if isinstance(longs, (list, tuple)) and longs and isinstance(longs[0], int):
            out[_strip_ns(str(key))] = decode_heightmap(list(longs), bits)
    return out


def decode_light(data: dict) -> dict:
    """Split the masked light arrays of map_chunk / update_light by section."""
    out: dict[str, dict[int, bytes]] = {"sky": {}, "block": {}}
    for kind, mask_key, arrays_key, _empty in _LIGHT_KEYS:
        arrays = data.get(arrays_key) or []
        index = 0
        for word_index, word in enumerate(data.get(mask_key) or []):
            for bit in range(64):
                if not (int(word) >> bit) & 1:
                    continue
                if index >= len(arrays):
                    break
                out[kind][(word_index << 6) + bit] = bytes(bytearray(arrays[index]))
                index += 1
    return out


def _read_records(r: Reader) -> list[int]:
    """Fallback: records straight off the wire if the decoder did not run."""
    r.read(8)  # packed chunk coordinates
    return [r.varint() for _ in range(r.varint())]
