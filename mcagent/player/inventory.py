"""Player inventory, open containers and the carried (cursor) stack.

Wire facts verified against a live 1.21.1 server.

A ``Slot`` is ``itemCount`` first: 0 means air and nothing else follows.  When it
is non-zero the stack carries ``itemId`` plus a *component diff* -- the added
components (each a name from a mapper, e.g. ``damage``, ``enchantments``, and a
schema-selected payload type) and the ids of components removed relative to the
item's defaults.  Storing components by name keeps the model readable when a mod
adds new ones: an unknown component simply lands in :attr:`ItemStack.components`.

The player's own container is window 0, and its slot numbering is not the same as
the server's internal ``PlayerInventory`` indices.  Measured by filling every
slot through ``/item replace`` and reading the resulting ``set_slot`` packets:

    0        2x2 crafting result
    1-4      crafting grid
    5-8      helmet, chestplate, leggings, boots
    9-35     the three inventory rows (internal indices 9-35)
    36-44    the hotbar, left to right (internal indices 0-8)
    45       off hand

``set_slot`` and ``window_items`` both carry a ``stateId`` that strictly
increases; the server rejects ``window_click`` with a stale one, so it has to be
echoed back.  ``windowId`` -1 in ``set_slot`` addresses the cursor stack.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from ..world.items import ItemRegistry, items as default_items

#: window 0 slot ids, see the module docstring
SLOT_NAMES: dict[int, str] = {0: "crafting.result"}
SLOT_NAMES.update({i: f"crafting.grid{i - 1}" for i in range(1, 5)})
SLOT_NAMES.update({5: "armor.head", 6: "armor.chest", 7: "armor.legs", 8: "armor.feet"})
SLOT_NAMES.update({i: f"inventory.{i - 9}" for i in range(9, 36)})
SLOT_NAMES.update({i: f"hotbar.{i - 36}" for i in range(36, 45)})
SLOT_NAMES[45] = "offhand"

HOTBAR_BASE = 36
INVENTORY_BASE = 9
ARMOR_SLOTS = (5, 6, 7, 8)
OFFHAND_SLOT = 45
CURSOR_WINDOW = -1
#: the last 36 slots of any container screen are ours (27 rows + hotbar)
PLAYER_TAIL = 36

AIR = {"itemCount": 0}


@dataclass
class ItemStack:
    """One decoded ``Slot``."""

    item_id: int | None = None
    count: int = 0
    components: dict = field(default_factory=dict)
    removed_components: tuple = ()

    @classmethod
    def from_wire(cls, data) -> "ItemStack":
        if not isinstance(data, dict):
            return cls()
        count = int(data.get("itemCount") or 0)
        if count <= 0:
            return cls()
        return cls(
            item_id=int(data.get("itemId") or 0),
            count=count,
            components={c["type"]: c.get("data")
                        for c in data.get("components") or ()
                        if isinstance(c, dict) and c.get("type")},
            removed_components=tuple(
                c.get("type") for c in data.get("removeComponents") or ()
                if isinstance(c, dict)),
        )

    @property
    def is_air(self) -> bool:
        return self.item_id is None or self.count <= 0

    def component(self, name: str, default=None):
        return self.components.get(name, default)

    @property
    def damage(self) -> int | None:
        value = self.components.get("damage")
        return None if value is None else int(value)

    @property
    def max_damage(self) -> int | None:
        value = self.components.get("max_damage")
        return None if value is None else int(value)

    def to_dict(self, registry: ItemRegistry | None = None) -> dict:
        if self.is_air:
            return {"item": None}
        registry = registry or default_items()
        out = {"item": registry.name(self.item_id), "count": self.count, "id": self.item_id}
        if self.damage is not None and self.max_damage:
            out["durability"] = f"{self.max_damage - self.damage}/{self.max_damage}"
        interesting = {k: v for k, v in self.components.items()
                       if k in ("enchantments", "custom_name", "lore", "stored_enchantments",
                                "damage", "max_damage", "count", "attribute_modifiers")}
        if interesting:
            out["components"] = list(interesting)
        return out


class Inventory:
    """Everything the server has told us about what we are carrying."""

    def __init__(self, registry: ItemRegistry | None = None):
        self.items = registry or default_items()
        #: window 0, the player screen handler
        self.slots: dict[int, ItemStack] = {}
        #: window id -> {"type": int, "title": ..., "slots": {index: ItemStack}}
        self.windows: dict[int, dict] = {}
        self.state_id: int = 0
        self.cursor = ItemStack()
        self.held: int = 0
        self.opened: int | None = None
        #: last ``craft_recipe_response`` per window (3x3 grid result confirmation)
        self.craft_result: dict[int, str] = {}
        self.craft_progress: dict[int, tuple[int, int]] = {}
        self.errors: list[str] = []

    # -- inbound -----------------------------------------------------------
    def on_set_slot(self, data: dict) -> None:
        window = int(data.get("windowId") or 0)
        self._note_state(data.get("stateId"))
        stack = ItemStack.from_wire(data.get("item"))
        if window == CURSOR_WINDOW:
            self.cursor = stack
            return
        slot = int(data.get("slot") or 0)
        if window == 0:
            self.slots[slot] = stack
            return
        target = self.windows.setdefault(window, {"type": None, "title": None, "slots": {}})
        target["slots"][slot] = stack

    def on_window_items(self, data: dict) -> None:
        window = int(data.get("windowId") or 0)
        self._note_state(data.get("stateId"))
        stacks = [ItemStack.from_wire(entry) for entry in data.get("items") or ()]
        self.cursor = ItemStack.from_wire(data.get("carriedItem"))
        if window == 0:
            self.slots = {index: stack for index, stack in enumerate(stacks)}
            return
        target = self.windows.setdefault(window, {"type": None, "title": None, "slots": {}})
        target["slots"] = {index: stack for index, stack in enumerate(stacks)}

    def on_open_window(self, data: dict) -> None:
        window = int(data.get("windowId") or 0)
        self.opened = window
        self.windows[window] = {
            "type": int(data.get("inventoryType") or 0),
            "title": data.get("windowTitle"),
            "slots": self.windows.get(window, {}).get("slots", {}),
        }

    def on_close_window(self, data: dict) -> None:
        window = int(data.get("windowId") or 0)
        self.windows.pop(window, None)
        if self.opened == window:
            self.opened = None
        # the client drops its cursor when a container closes server-side
        self.cursor = ItemStack()

    def on_held_slot(self, data: dict) -> None:
        self.held = int(data.get("slot") or 0) & 0xFF

    def on_craft_progress(self, data: dict) -> None:
        window = int(data.get("windowId") or 0)
        self.craft_progress[window] = (int(data.get("property") or 0), int(data.get("value") or 0))

    def on_craft_result(self, data: dict) -> None:
        self.craft_result[int(data.get("windowId") or 0)] = str(data.get("recipe") or "")

    def _note_state(self, value) -> None:
        if value is None:
            return
        try:
            self.state_id = int(value)
        except (TypeError, ValueError):
            self.errors.append(f"bad stateId {value!r}")

    # -- lookups -----------------------------------------------------------
    def slot(self, where, window: int | None = None) -> ItemStack:
        """Fetch a slot by window id, or by name (``"hotbar.0"``, ``"offhand"``)."""
        where = self.slot_index(where)
        target = self.slots if window in (None, 0) else (self.windows.get(window) or {}).get("slots", {})
        return target.get(int(where), ItemStack())

    def name_of(self, index: int, window: int = 0) -> str:
        if window == 0:
            return SLOT_NAMES.get(index, f"slot{index}")
        return f"window{window}:{index}"

    def held_stack(self) -> ItemStack:
        """The main-hand stack the server says we are holding."""
        return self.slot(HOTBAR_BASE + self.held)

    def offhand_stack(self) -> ItemStack:
        return self.slot(OFFHAND_SLOT)

    def hotbar(self) -> list[ItemStack]:
        return [self.slot(HOTBAR_BASE + i) for i in range(9)]

    def armor(self) -> list[ItemStack]:
        return [self.slot(i) for i in ARMOR_SLOTS]

    def all_stacks(self) -> list[tuple[str, ItemStack]]:
        return [(SLOT_NAMES.get(index, f"slot{index}"), stack)
                for index, stack in sorted(self.slots.items()) if not stack.is_air]

    def count(self, name: str) -> int:
        needle = _bare(name)
        return sum(stack.count for stack in self.slots.values()
                   if not stack.is_air and _bare(self.items.name(stack.item_id)) == needle)

    def find(self, name: str) -> list[tuple[str, int, ItemStack]]:
        """Where an item lives: [(slot name, window slot id, stack)]."""
        needle = _bare(name)
        out = []
        for index, stack in sorted(self.slots.items()):
            if not stack.is_air and _bare(self.items.name(stack.item_id)) == needle:
                out.append((SLOT_NAMES.get(index, f"slot{index}"), index, stack))
        return out

    def empty_hotbar(self) -> list[int]:
        return [i for i in range(9) if self.slot(HOTBAR_BASE + i).is_air]

    # -- container numbering -----------------------------------------------
    def player_base(self, window: int) -> int | None:
        """Where the player's own 36 slots start inside an open ``window``.

        Every container screen ends with the same 36 slots -- 27 inventory rows
        first, then the hotbar -- so the offset is the slot count minus 36.  A
        chest is 27 + 36 = 63 slots, so its copy of hotbar slot 0 is slot 54;
        addressing ``36`` there would be the fourth chest row instead.
        """
        info = self.windows.get(int(window))
        if not info:
            return None
        slots = info.get("slots") or {}
        total = (max(slots) + 1) if slots else int(info.get("count") or 0)
        if total <= PLAYER_TAIL:
            return None
        return total - PLAYER_TAIL

    def to_window_slot(self, where, window: int) -> int:
        """Re-express a player-screen slot in ``window``'s numbering."""
        index = where if isinstance(where, int) else self.slot_index(where)
        if window in (0, None) or index < INVENTORY_BASE:
            return index
        base = self.player_base(window)
        if base is None:
            raise KeyError(f"window {window} has no player inventory mapped")
        if index < HOTBAR_BASE:
            return base + (index - INVENTORY_BASE)
        if index < HOTBAR_BASE + 9:
            return base + 27 + (index - HOTBAR_BASE)
        if index == OFFHAND_SLOT:
            raise KeyError("the offhand is not part of a container window")
        raise KeyError(f"{index} is not a player inventory slot")

    def slot_index(self, where) -> int:
        """``"hotbar.0"``/``"offhand"`` -> the window-0 slot id."""
        if isinstance(where, int):
            return where
        matches = [index for index, name in SLOT_NAMES.items() if name == where]
        if not matches:
            raise KeyError(f"unknown player slot {where!r}")
        return matches[0]

    def damageable(self) -> list[tuple[str, int, int]]:
        """[(slot, damage, max_damage)] for anything that can break."""
        out = []
        for index, stack in sorted(self.slots.items()):
            if stack.is_air or stack.damage is None or not stack.max_damage:
                continue
            out.append((SLOT_NAMES.get(index, f"slot{index}"), stack.damage, stack.max_damage))
        return out

    def summary(self, limit: int = 40) -> dict:
        return {
            "held": self.held,
            "stateId": self.state_id,
            "openWindow": self.opened,
            "cursor": self.cursor.to_dict(self.items).get("item"),
            "hotbar": [(self.items.name(s.item_id) if not s.is_air else None, s.count)
                       for s in self.hotbar()],
            "armor": [self.items.name(s.item_id) if not s.is_air else None for s in self.armor()],
            "offhand": self.offhand_stack().to_dict(self.items).get("item"),
            "stacks": [
                {"slot": SLOT_NAMES.get(index, f"slot{index}"), **stack.to_dict(self.items)}
                for index, stack in sorted(self.slots.items()) if not stack.is_air
            ][:limit],
            "windows": {
                window: {"type": info.get("type"), "slots": len(info.get("slots") or {})}
                for window, info in self.windows.items()
            },
        }


def _bare(name) -> str:
    if not name:
        return ""
    return str(name).split(":", 1)[-1]
