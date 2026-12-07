"""Chunk column (map_chunk / update_light) decoding for 1.21.1.

Wire layout of the ``chunkData`` byte array, verified against live vanilla
1.21.1 packets (see ``tests/test_chunk.py``)::

    for each section index i:
        blocks:  i16BE solid_count, u8 bits_per_block, <palette container>
        biomes:  u8 bits_per_biome,                     <palette container>

A palette container is one of three forms selected by the ``bits`` byte:

    0                -> single value: varint value, then one padding u8
    > MAX_LOCAL_BITS -> direct: state ids stored straight in the long array
    otherwise        -> indirect: varint palette length + varint entries

In all non-single cases the long array is preceded by a varint count of
i64s, and each value is packed least-significant-bit first across longs
(Mojang's ``PackedIntegerArray``).
"""

from __future__ import annotations

from dataclasses import dataclass, field

from ..protocol.buffer import ProtocolError, Reader

SECTION_VOLUME = 16 * 16 * 16
BIOME_VOLUME = SECTION_VOLUME // (4 * 4 * 4)  # 64
MAX_LOCAL_BLOCK_BITS = 8
MAX_LOCAL_BIOME_BITS = 3
LONGS_FOR_BITS = {b: (SECTION_VOLUME * b + 63) // 64 for b in range(1, 17)}
BIOME_LONGS = {(BIOME_VOLUME * b + 63) // 64: b for b in range(1, 7)}


def _unpack_longs(longs: list[int], bits: int, count: int) -> list[int]:
    """Expand a Mojang packed long array into ``count`` values."""
    out = [0] * count
    per = max(1, 64 // bits)
    mask = (1 << bits) - 1
    idx = 0
    for lv in longs:
        # sign-extend to 64 bits so shifts behave
        v = lv & 0xFFFFFFFFFFFFFFFF
        for off in range(0, bits * per, bits):
            if idx >= count:
                return out
            out[idx] = (v >> off) & mask
            idx += 1
    return out


@dataclass
class PaletteContainer:
    kind: str  # "single" | "indirect" | "direct"
    bits: int
    value: int = 0
    palette: list[int] = field(default_factory=list)
    indices: list[int] = field(default_factory=list)

    def values(self, count: int) -> list[int]:
        if self.kind == "single":
            return [self.value] * count
        if self.kind == "indirect":
            return [self.palette[i] if i < len(self.palette) else 0 for i in self.indices]
        return self.indices

    def get(self, index: int) -> int:
        if self.kind == "single":
            return self.value
        if self.kind == "indirect":
            i = self.indices[index]
            return self.palette[i] if i < len(self.palette) else 0
        return self.indices[index]


def _read_container(r: Reader, bits: int, capacity: int, max_local: int,
                    size_prefix: bool = True) -> PaletteContainer:
    if bits == 0:
        value = r.varint()
        if size_prefix:
            r.u8()  # size prefix of the (empty) long array, always zero
        return PaletteContainer("single", 0, value=value)
    if bits > max_local:
        n = r.varint() if size_prefix else (capacity * bits + 63) // 64
        longs = [r.i64() for _ in range(n)]
        return PaletteContainer("direct", bits, indices=_unpack_longs(longs, bits, capacity))
    plen = r.varint()
    palette = [r.varint() for _ in range(plen)]
    n = r.varint() if size_prefix else (capacity * bits + 63) // 64
    longs = [r.i64() for _ in range(n)]
    return PaletteContainer("indirect", bits, palette=palette,
                            indices=_unpack_longs(longs, bits, capacity))


@dataclass
class ChunkSection:
    blocks: PaletteContainer
    biomes: PaletteContainer
    solid_count: int


@dataclass
class ChunkColumn:
    x: int
    z: int
    sections: list[ChunkSection]
    # local edits (mining, placing) live here instead of re-packing palettes -
    # the server is the source of truth and re-sends full sections anyway
    patches: dict[tuple[int, int], int] = field(default_factory=dict)
    biome_patches: dict[tuple[int, int], int] = field(default_factory=dict)
    heightmaps: dict[str, list[int]] = field(default_factory=dict)

    @staticmethod
    def index(lx: int, ly: int, lz: int) -> int:
        """Block index inside a section: y major, then z, x fastest."""
        return ly << 8 | lz << 4 | lx

    @staticmethod
    def biome_index(lx: int, ly: int, lz: int) -> int:
        return (ly >> 2) << 4 | (lz >> 2) << 2 | (lx >> 2)

    def state_id(self, lx: int, y: int, lz: int, min_y: int) -> int:
        i = (y - min_y) >> 4
        if not 0 <= i < len(self.sections):
            return 0
        idx = self.index(lx & 15, (y - min_y) & 15, lz & 15)
        hit = self.patches.get((i, idx))
        if hit is not None:
            return hit
        return self.sections[i].blocks.get(idx)

    def set_state(self, lx: int, y: int, lz: int, min_y: int, state: int) -> bool:
        i = (y - min_y) >> 4
        if not 0 <= i < len(self.sections):
            return False
        idx = self.index(lx & 15, (y - min_y) & 15, lz & 15)
        if self.sections[i].blocks.get(idx) == state:
            self.patches.pop((i, idx), None)
        else:
            self.patches[(i, idx)] = state
        return True

    def biome(self, lx: int, y: int, lz: int, min_y: int) -> int:
        i = (y - min_y) >> 4
        if not 0 <= i < len(self.sections):
            return 0
        idx = self.biome_index(lx & 15, (y - min_y) & 15, lz & 15)
        hit = self.biome_patches.get((i, idx))
        if hit is not None:
            return hit
        return self.sections[i].biomes.get(idx)

    def set_biome(self, lx: int, y: int, lz: int, min_y: int, biome: int) -> bool:
        i = (y - min_y) >> 4
        if not 0 <= i < len(self.sections):
            return False
        idx = self.biome_index(lx & 15, (y - min_y) & 15, lz & 15)
        if self.sections[i].biomes.get(idx) == biome:
            self.biome_patches.pop((i, idx), None)
        else:
            self.biome_patches[(i, idx)] = biome
        return True

    def non_air_indices(self, min_y: int) -> list[tuple[int, int, int, int]]:
        """(local x, world y, local z, state id) for every non-air block."""
        out = []
        for i, sec in enumerate(self.sections):
            base_y = min_y + i * 16
            if sec.blocks.kind == "single":
                if not sec.blocks.value:
                    continue
                for ly in range(16):
                    for lz in range(16):
                        for lx in range(16):
                            out.append((lx, base_y + ly, lz, sec.blocks.value))
                continue
            vals = sec.blocks.values(SECTION_VOLUME)
            for idx, sid in enumerate(vals):
                if sid:
                    out.append((idx & 15, base_y + (idx >> 8), (idx >> 4) & 15, sid))
        for (i, idx), sid in self.patches.items():
            out.append((idx & 15, min_y + i * 16 + (idx >> 8), (idx >> 4) & 15, sid))
        return out


def parse_chunk_data(data: bytes, num_sections: int, max_block_bits: int = 15,
                     max_biome_bits: int = 6, size_prefix: bool = True) -> list[ChunkSection]:
    r = Reader(data)
    sections: list[ChunkSection] = []
    for i in range(num_sections):
        solid = r.i16()
        block_bits = r.u8()
        if block_bits > max_block_bits:
            raise ProtocolError(f"section {i}: bits per block too big {block_bits}")
        blocks = _read_container(r, block_bits, SECTION_VOLUME, MAX_LOCAL_BLOCK_BITS,
                                 size_prefix)
        biome_bits = r.u8()
        if biome_bits > max_biome_bits:
            raise ProtocolError(f"section {i}: bits per biome too big {biome_bits}")
        biomes = _read_container(r, biome_bits, BIOME_VOLUME, MAX_LOCAL_BIOME_BITS,
                                 size_prefix)
        sections.append(ChunkSection(blocks, biomes, solid))
    if r.rest():
        raise ProtocolError(f"chunkData has {r.rest()} trailing bytes after "
                            f"{num_sections} sections")
    return sections


def decode_heightmap(longs: list[int], bits: int, count: int = 256) -> list[int]:
    """Unpack a chunk heightmap: ``bits`` per column, LSB-first across longs."""
    out = [0] * count
    per = 64 // bits if bits else 0
    mask = (1 << bits) - 1
    index = 0
    for value in longs:
        v = value & 0xFFFFFFFFFFFFFFFF
        for shift in range(0, bits * per, bits):
            if index >= count:
                return out
            out[index] = (v >> shift) & mask
            index += 1
    return out


def heightmap_bits(world_height: int) -> int:
    needed = world_height + 1
    bits = 1
    while (1 << bits) < needed:
        bits += 1
    return bits
