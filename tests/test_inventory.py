"""Inventory model, checked against a packet captured from a live server.

``tests/data/packets/0x13_window_items.bin`` is a real ``window_items`` for the
player screen handler, so the slot numbering below is the server's, not a guess:
36-44 carried the hotbar contents the bot was holding.
"""

import json
import os

from mcagent.player.inventory import HOTBAR_BASE, Inventory, ItemStack
from mcagent.protocol.schema import load_schema
from mcagent.world.items import items

HERE = os.path.dirname(os.path.abspath(__file__))
VECTORS = os.path.join(HERE, "data", "packets")


def decoded(name, packet_id):
    with open(os.path.join(VECTORS, name), "rb") as handle:
        body = handle.read()
    schema = load_schema("1.21.1").states["play"]["toClient"]
    label, data = schema.decode(packet_id, body)
    assert label == name.split("_", 1)[1].replace(".bin", "")
    return data


def test_live_window_items_fills_the_hotbar():
    data = decoded("0x13_window_items.bin", 0x13)
    inv = Inventory()
    inv.on_window_items(data)
    assert inv.state_id == data["stateId"] == 1
    hotbar = inv.hotbar()
    assert [item.count for item in hotbar] == [9, 1, 15, 1, 1, 1, 1, 0, 0]
    assert inv.items.name(hotbar[0].item_id) == "stone"
    assert inv.items.name(hotbar[2].item_id) == "cooked_beef"
    assert inv.count("cooked_beef") == 15
    assert inv.slot(HOTBAR_BASE + 5).components["damage"] == 7
    assert inv.slot("hotbar.5").components["lore"] == ["hi"]
    assert inv.offhand_stack().is_air
    assert inv.cursor.is_air
    assert inv.find("diamond_sword")[0][0] == "hotbar.1"
    assert [name for name, _, _ in inv.find("diamond_sword")] == [
        "hotbar.1", "hotbar.3", "hotbar.4"]


def test_slot_names_follow_the_measured_layout():
    # /item replace + set_slot showed 5-8 = head..feet and 45 = off hand
    assert inv_layout_name(5) == "armor.head"
    assert inv_layout_name(8) == "armor.feet"
    assert inv_layout_name(9) == "inventory.0"
    assert inv_layout_name(35) == "inventory.26"
    assert inv_layout_name(36) == "hotbar.0"
    assert inv_layout_name(44) == "hotbar.8"
    assert inv_layout_name(45) == "offhand"
    assert inv_layout_name(0) == "crafting.result"
    assert inv_layout_name(1) == "crafting.grid0"


def inv_layout_name(index):
    from mcagent.player.inventory import SLOT_NAMES
    return SLOT_NAMES[index]


def test_air_slots_are_empty_stacks():
    assert ItemStack.from_wire({"itemCount": 0}).is_air
    assert ItemStack.from_wire(None).is_air
    stack = ItemStack.from_wire({"itemCount": 3, "itemId": items().id("sand"),
                                 "components": [], "removeComponents": []})
    assert not stack.is_air and stack.count == 3
    assert stack.to_dict()["item"] == "sand"


def test_single_slot_updates_and_cursor_window():
    inv = Inventory()
    diamond = items().id("diamond")
    inv.on_set_slot({"windowId": 0, "stateId": 7, "slot": 45,
                     "item": {"itemCount": 1, "itemId": diamond}})
    assert inv.offhand_stack().item_id == diamond
    assert inv.state_id == 7
    inv.on_set_slot({"windowId": -1, "stateId": 8, "slot": -32768,
                     "item": {"itemCount": 2, "itemId": 1}})
    assert inv.cursor.count == 2 and inv.state_id == 8
    # window -1 must not leak into the player container
    assert 45 in inv.slots and -32768 not in inv.slots


def test_container_windows_are_tracked_separately():
    inv = Inventory()
    inv.on_open_window({"windowId": 3, "inventoryType": 1, "windowTitle": {"text": "Chest"}})
    inv.on_window_items({"windowId": 3, "stateId": 20,
                         "items": [{"itemCount": 64, "itemId": 1}, {"itemCount": 0}],
                         "carriedItem": {"itemCount": 0}})
    inv.on_set_slot({"windowId": 3, "stateId": 21, "slot": 1,
                     "item": {"itemCount": 5, "itemId": items().id("oak_planks")}})
    assert inv.opened == 3 and inv.state_id == 21
    assert inv.slot(0, window=3).count == 64
    assert inv.items.name(inv.slot(1, window=3).item_id) == "oak_planks"
    assert inv.slots == {}
    inv.on_close_window({"windowId": 3})
    assert inv.opened is None and 3 not in inv.windows
    assert inv.cursor.is_air


def test_held_slot_and_summary():
    inv = Inventory()
    inv.on_window_items(json.loads(json.dumps({
        "windowId": 0, "stateId": 2,
        "items": [{"itemCount": 0}] * 46, "carriedItem": {"itemCount": 0}})))
    inv.on_set_slot({"windowId": 0, "stateId": 3, "slot": HOTBAR_BASE + 2,
                     "item": {"itemCount": 4, "itemId": items().id("wheat")}})
    inv.on_held_slot({"slot": 2})
    assert inv.held == 2
    assert inv.items.name(inv.held_stack().item_id) == "wheat"
    summary = inv.summary()
    assert summary["held"] == 2 and summary["stateId"] == 3
    assert summary["hotbar"][2] == ("wheat", 4)
