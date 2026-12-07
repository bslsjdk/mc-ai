"""Block state registry for 1.21.1.

The wire never names a block, it sends 16-bit *state ids*.  ``blocks.json``
gives each block a ``minStateId``/``maxStateId`` span and a ``defaultState``;
states inside the span enumerate the property combinations with the **last**
property varying fastest (verified against a live server, see
``tests/test_decode_vectors.py``).

Everything is derived from the vendored data file, so supporting a new version
is a data drop rather than a code change.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass

DATA_DIR = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "data")

# blocks.json leaves "values" out of boolean properties.
_BOOL_VALUES = ("true", "false")

# Blocks without a collision box (plus fluids, which the player moves through).
NON_SOLID = frozenset({
    "air", "cave_air", "void_air", "water", "lava",
    "torch", "wall_torch", "soul_torch", "soul_wall_torch",
    "redstone_torch", "redstone_wall_torch", "unpowered_repeater",
    "oak_sapling", "spruce_sapling", "birch_sapling", "jungle_sapling",
    "acacia_sapling", "dark_oak_sapling", "mangrove_propagule",
    "cherry_sapling", "bamboo_sapling", "azalea", "flowering_azalea",
    "short_grass", "grass", "fern", "dead_bush", "seagrass", "tall_seagrass",
    "vine", "glow_lichen", "sunflower", "lilac", "rose_bush", "peony",
    "large_fern", "tall_grass", "bamboo", "sugar_cane",
    "brown_mushroom", "red_mushroom", "crimson_fungus", "warped_fungus",
    "crimson_roots", "warped_roots", "nether_sprouts", "twisting_vines",
    "weeping_vines", "kelp_plant", "kelp", "snow", "fire", "soul_fire",
    "ladder", "scaffolding", "lever", "tripwire", "tripwire_hook",
    "structure_void", "light", "big_dripleaf_stem", "small_dripleaf_block",
    "hanging_roots", "spawner", "brush", "dirt_path", "farmland",
})


@dataclass(frozen=True)
class BlockInfo:
    id: int
    name: str
    min_state_id: int
    max_state_id: int
    default_state: int
    hardness: float
    resistance: float
    stack_size: int
    diggable: bool
    harvest_tools: tuple[int, ...]
    material: str
    properties: tuple[str, ...]
    domains: tuple[tuple[str, ...], ...]

    @property
    def is_air(self) -> bool:
        return self.name in ("air", "cave_air", "void_air")

    @property
    def solid(self) -> bool:
        return self.name not in NON_SOLID

    @property
    def instant_break(self) -> bool:
        return self.hardness == 0 and self.diggable


class BlockRegistry:
    """State-id <-> block name, derived from ``blocks.json``.

    A block's state ids are a contiguous span starting at ``minStateId``.  The
    offset inside the span is the mixed-radix index of the property values in
    the order ``blocks.json`` lists them, with the **last** property varying
    fastest and boolean properties ordered ``true, false``.  Both details were
    confirmed against a live server (``tests/test_decode_vectors.py`` reads a
    captured set of ``/setblock`` observations), because the file itself only
    says ``num_values`` for booleans.
    """

    def __init__(self, version: str = "1.21.1"):
        path = os.path.join(DATA_DIR, "pc", version, "blocks.json")
        with open(path, "r", encoding="utf-8") as fh:
            raw = json.load(fh)
        self.by_name: dict[str, BlockInfo] = {}
        self.by_state: dict[int, tuple[BlockInfo, tuple[str, ...]]] = {}
        for entry in raw:
            names, domains = [], []
            for prop in entry.get("states") or ():
                values = prop.get("values")
                if values is None:
                    # booleans (and any property the dump omits values for)
                    count = int(prop.get("num_values") or 2)
                    values = _BOOL_VALUES if count == 2 else [str(i) for i in range(count)]
                names.append(prop["name"])
                domains.append(tuple(str(v) for v in values))
            info = BlockInfo(
                id=entry["id"], name=entry["name"],
                min_state_id=entry["minStateId"], max_state_id=entry["maxStateId"],
                default_state=entry["defaultState"],
                hardness=float(entry.get("hardness") or 0.0),
                resistance=float(entry.get("resistance") or 0.0),
                stack_size=int(entry.get("stackSize") or 1),
                diggable=bool(entry.get("diggable")),
                # harvestTools maps item id -> true; the ids are the keys
                harvest_tools=tuple(sorted(int(k) for k in (entry.get("harvestTools") or {}))),
                material=entry.get("material") or "",
                properties=tuple(names), domains=tuple(domains),
            )
            self.by_name[info.name] = info
            count = 1
            for domain in domains:
                count *= len(domain)
            for offset in range(count):
                state = info.min_state_id + offset
                if state > info.max_state_id:
                    break
                self.by_state[state] = (info, _decode_offset(offset, domains))
        self.min_state_id = min(i.min_state_id for i in self.by_name.values())
        self.max_state_id = max(i.max_state_id for i in self.by_name.values())

    # -- lookups -----------------------------------------------------------
    def info(self, state_id: int) -> BlockInfo | None:
        got = self.by_state.get(state_id)
        return got[0] if got else None

    def name(self, state_id: int) -> str:
        got = self.by_state.get(state_id)
        return got[0].name if got else f"unknown({state_id})"

    def properties(self, state_id: int) -> dict[str, str]:
        got = self.by_state.get(state_id)
        if not got:
            return {}
        return dict(zip(got[0].properties, got[1]))

    def state(self, name: str, **props: str) -> int:
        """State id of ``name`` with ``props``; unspecified props keep default."""
        info = self.by_name.get(name)
        if info is None:
            raise KeyError(f"unknown block {name!r}")
        if not info.properties:
            return info.min_state_id
        wanted = self.properties(info.default_state)
        wanted.update({k: str(v).lower() for k, v in props.items()})
        return self._encode(info, wanted)

    def _encode(self, info: BlockInfo, wanted: dict[str, str]) -> int:
        offset = 0
        for index, (pname, domain) in enumerate(zip(info.properties, info.domains)):
            want = wanted.get(pname, domain[0])
            if want not in domain:
                raise KeyError(f"{info.name} has no value {pname}={want}")
            weight = 1
            for later in info.domains[index + 1:]:
                weight *= len(later)
            offset += domain.index(want) * weight
        return info.min_state_id + offset

    def is_solid_state(self, state_id: int) -> bool:
        info = self.info(state_id)
        return bool(info and info.solid)


def _decode_offset(offset: int, domains: tuple[tuple[str, ...], ...]) -> tuple[str, ...]:
    """Split a state offset into per-property values, last property fastest."""
    values = [""] * len(domains)
    rest = offset
    for index in range(len(domains) - 1, -1, -1):
        domain = domains[index]
        values[index] = domain[rest % len(domain)]
        rest //= len(domain)
    return tuple(values)


_registry: BlockRegistry | None = None


def blocks(version: str = "1.21.1") -> BlockRegistry:
    global _registry
    if _registry is None:
        _registry = BlockRegistry(version)
    return _registry
