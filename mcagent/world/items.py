"""Item, tool and food tables for 1.21.1, plus the mining-time estimate.

Everything is derived from the three vendored minecraft-data files:

``items.json``     numeric item ids (the wire uses these in ``Slot`` packets)
``materials.json`` ``{block material: {item id: mining speed}}``
``foods.json``     food points and saturation

The tick formula is the one the server applies (verified against a live
1.21.1 server, see ``docs/protocol-notes.md``)::

    speed      = materials[block.material][held item id]  or 1.0 when no tool
                 + efficiency * efficiency + 1, * (1 + 0.2 * (haste + 1)),
                 * 0.2 when the player is off the ground
    ticks      = hardness * (harvestable ? 30 : 100) / speed

giving the familiar 23 ticks for stone with a wooden pickaxe, 15 for dirt by
hand and 9.4 s for obsidian with a diamond pickaxe.  The server still owns the
answer -- :class:`~mcagent.player.controller.Controller` waits for the
``acknowledge_block_change`` -- so this is only used to pick tools and report.
"""

from __future__ import annotations

import json
import math
import os
from dataclasses import dataclass

DATA_DIR = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "data")

TICKS_PER_SECOND = 20


@dataclass(frozen=True)
class ItemInfo:
    id: int
    name: str
    display_name: str
    stack_size: int


@dataclass(frozen=True)
class DigEstimate:
    """How long a block takes to break, and whether items come out of it."""

    ticks: int
    harvestable: bool
    speed: float
    instant: bool

    @property
    def seconds(self) -> float:
        return self.ticks / TICKS_PER_SECOND


class ItemRegistry:
    def __init__(self, version: str = "1.21.1"):
        root = os.path.join(DATA_DIR, "pc", version)
        with open(os.path.join(root, "items.json"), encoding="utf-8") as fh:
            items = json.load(fh)
        with open(os.path.join(root, "materials.json"), encoding="utf-8") as fh:
            self.materials = json.load(fh)
        with open(os.path.join(root, "foods.json"), encoding="utf-8") as fh:
            foods = json.load(fh)
        self.byId: dict[int, ItemInfo] = {}
        self.byName: dict[str, int] = {}
        for entry in items:
            info = ItemInfo(int(entry["id"]), entry["name"], entry.get("displayName") or entry["name"],
                            int(entry.get("stackSize") or 1))
            self.byId[info.id] = info
            self.byName.setdefault(info.name, info.id)
        self.foods = {e["name"]: e for e in foods}
        # which tool class each id in a "mineable/<tool>" table belongs to
        self.tool_kind: dict[int, str] = {}
        for key, table in self.materials.items():
            if key.startswith("mineable/"):
                for item in table:
                    self.tool_kind[int(item)] = key.split("/", 1)[1]

    # -- identity ----------------------------------------------------------
    def info(self, item_id) -> ItemInfo | None:
        if isinstance(item_id, str):
            item_id = self.byName.get(_bare(item_id))
            if item_id is None:
                return None
        return self.byId.get(int(item_id))

    def id(self, name) -> int | None:
        if name is None:
            return None
        if isinstance(name, int):
            return name
        return self.byName.get(_bare(name))

    def name(self, item_id) -> str:
        got = self.byId.get(int(item_id)) if item_id is not None else None
        return got.name if got else f"item#{item_id}"

    def stack_size(self, item_id) -> int:
        got = self.info(item_id)
        return got.stack_size if got else 64

    def is_food(self, item_id) -> bool:
        got = self.info(item_id)
        return bool(got and got.name in self.foods)

    def food(self, item_id) -> dict | None:
        got = self.info(item_id)
        return self.foods.get(got.name) if got else None

    # -- tools -------------------------------------------------------------
    def _tool_tables(self, block) -> list[dict]:
        """Material tables that apply to ``block``.

        ``blocks.json`` stores only one ``material`` string, but a block carries
        several tool tags at once -- obsidian is both ``mineable/pickaxe`` and
        ``incorrect_for_wooden_tool`` -- and only the first table lists the
        diamond speed.  The harvest-tool list names the missing kinds, so both
        sources are merged.
        """
        keys = [k for k in (block.material or "").split(";") if k]
        for item in getattr(block, "harvest_tools", ()) or ():
            kind = self.tool_kind.get(item)
            if kind and f"mineable/{kind}" not in keys:
                keys.append(f"mineable/{kind}")
        return [self.materials.get(k) or {} for k in keys]

    def speed_for(self, block, item_id: int | None) -> float:
        """Mining speed of ``item_id`` on ``block``; 1.0 is the bare-hand baseline."""
        if item_id is None:
            return 1.0
        key = str(int(item_id))
        best = 1.0
        for table in self._tool_tables(block):
            value = table.get(key)
            if value is not None:
                best = max(best, float(value))
        return best

    def can_harvest(self, block, item_id: int | None, creative: bool = False) -> bool:
        if creative:
            return True
        tools = getattr(block, "harvest_tools", ()) or ()
        if not tools:
            return True
        return item_id is not None and int(item_id) in tools

    def dig(self, block, item_id: int | None = None, *, on_ground: bool = True,
            haste: int = 0, efficiency: int = 0, creative: bool = False) -> DigEstimate:
        """Estimated ticks to break ``block`` with ``item_id`` in the main hand."""
        if block is None or not block.diggable or block.hardness < 0:
            return DigEstimate(-1, False, 0.0, False)
        harvestable = self.can_harvest(block, item_id, creative)
        if creative:
            return DigEstimate(1, True, 1.0, True)
        if block.hardness == 0:
            return DigEstimate(0, harvestable, 1.0, True)
        speed = self.speed_for(block, item_id)
        if efficiency > 0:
            speed += efficiency * efficiency + 1
        if haste > 0:
            speed *= 1.0 + 0.2 * (haste + 1)
        if not on_ground:
            speed *= 0.2
        if speed <= 0:
            return DigEstimate(-1, harvestable, 0.0, False)
        durability = block.hardness * (30 if harvestable else 100)
        return DigEstimate(max(1, math.ceil(durability / speed)), harvestable, speed, False)

    def best_tool(self, block, candidates) -> tuple[int | None, DigEstimate]:
        """Fastest of ``candidates`` (item ids or names) for ``block``.

        Harvesting beats speed: an item that yields no drops is only chosen when
        nothing harvestable is available.
        """
        best: tuple[int, DigEstimate] | None = None
        fallback: tuple[int, DigEstimate] | None = None
        for candidate in candidates:
            ident = self.id(candidate)
            if ident is None:
                continue
            estimate = self.dig(block, ident)
            if estimate.ticks < 0:
                continue
            if not estimate.harvestable:
                if fallback is None or estimate.ticks < fallback[1].ticks:
                    fallback = (ident, estimate)
                continue
            if best is None or estimate.ticks < best[1].ticks:
                best = (ident, estimate)
        if best:
            return best
        if fallback:
            return fallback
        return None, self.dig(block, None)


def _bare(name: str) -> str:
    return name.split(":", 1)[1] if ":" in name else name


_INSTANCES: dict[str, ItemRegistry] = {}


def items(version: str = "1.21.1") -> ItemRegistry:
    got = _INSTANCES.get(version)
    if got is None:
        got = _INSTANCES[version] = ItemRegistry(version)
    return got
