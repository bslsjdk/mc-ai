# mcagent-agent

The agent-facing orchestration layer for the Vanilla 1.21.1 Rust client.

This crate depends on the core runtime, independent navigation engine, and the
ClientWorld adapter. It does not own a second packet reader or duplicate player,
inventory, recipe, or world state.

## Current tool surface

Player and navigation:
- observe: synchronized player state, inventory snapshot, and current navigation task.
- navigate_to: start a route to a feet-block coordinate.
- cancel_navigation: stop the active route.
- select_hotbar_slot: select a vanilla hotbar slot.

Inventory:
- inventory_status: inspect player slots, hotbar, offhand, active container, cursor,
  pending action IDs, and drain action reconciliation events.
- quick_move_inventory_slot: use the active vanilla ScreenHandler shift-click route.
- move_inventory_to_hotbar: move a stack only into an empty hotbar slot.
- swap_inventory_with_hotbar: explicit number-key swap, including occupied slots.
- drop_one_inventory_item: drop one item.
- drop_inventory_stack: drop a full stack and requires confirm=true.
- collect_matching_items: use vanilla PICKUP_ALL with a non-empty cursor and empty anchor.

The host supplies LLM function calls to AgentSession::call_tool and drives
tick_navigation at the client movement cadence. It must continue calling
next_update on the same session and process returned packets in order. This
preserves vanilla control traffic and lets server position corrections rebase
navigation.

A successful movement update means the client wrote the corresponding vanilla
packet; it is not an acknowledgement that the server accepted it. Corrections,
world changes, and subsequent observations remain authoritative.
Inventory item names are resolved from the server-synchronized minecraft:item
registry, not a hard-coded vanilla ID table. This preserves correct names on
modded servers whose registry contains additional items or different IDs.
