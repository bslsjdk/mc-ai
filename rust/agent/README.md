# mcagent-agent

The agent-facing orchestration layer for the Vanilla 1.21.1 Rust client.

This crate depends on the core runtime, independent navigation engine, and the
ClientWorld adapter. It does not own a second packet reader or duplicate player,
inventory, recipe, or world state.

## Current tool surface

Player, navigation, mining, and placement:
- observe: synchronized player status, inventory snapshot, navigation task, and mining task.
- survey_terrain: inspect loaded terrain columns, true surface heights, pits, steps, climbable blocks, liquids, hazards, and unknown chunks (default radius 3, maximum 8).
- navigate_to: start a route to a feet-block coordinate.
- cancel_navigation: stop the active route.
- select_hotbar_slot: select a vanilla hotbar slot.
- start_mining_block: start vanilla block breaking for a loaded target within reach.
- cancel_mining_block: send vanilla ABORT_DESTROY_BLOCK for the active target.
- interact_block: right-click a loaded block (buttons, levers, doors, containers and stations) with either hand after face-hit/reach validation.
- use_item: use the selected main-hand or offhand item at the current player rotation.
- stop_using_item: release a held-use action such as bow draw, eating or shield use.
- place_block: place a supported simple-state vanilla block on a camera-targeted clicked face after collision/reach preflight.

Placement takes the clicked block, face, and normalized cursor coordinates from the host
camera-targeting layer. It checks the exact supplied face hit point against reach and
uses the merged collision-shape preflight before writing PlayerInteractBlock. The
server remains authoritative; "sent" is not a placement acknowledgement. The first
version supports only vanilla block items whose state range contains exactly one
state. Orientation/state-dependent blocks such as slabs, stairs, doors, and logs are
rejected until their vanilla state resolver is implemented. Modded block registries
are not yet mapped to the pinned vanilla shape table.

The host should call AgentSession::tick() once per client player tick. It advances
the active navigation or mining state machine; do not invoke it at LLM tool-call
frequency. Mining requires a synchronized game mode and player position, a loaded
known block, the current eye block for water-speed calculation, and an in-range
target. Survival and Creative are supported. Adventure is rejected until
CanBreak item predicates are modelled, and Spectator is rejected. The target
block/face must be supplied by the host's current camera-targeting layer; this
version checks reach and loaded block state but does not yet implement its own
outline-shape raycast. The server remains authoritative for whether the block
actually breaks.

Inventory:
- inventory_status: inspect player slots, hotbar, offhand, active container, cursor,
  pending action IDs, and drain action reconciliation events.
- quick_move_inventory_slot: use the active vanilla ScreenHandler shift-click route.
- move_inventory_to_hotbar: move a stack only into an empty hotbar slot.
- swap_inventory_with_hotbar: explicit number-key swap, including occupied slots.
- drop_one_inventory_item: drop one item.
- drop_inventory_stack: drop a full stack and requires confirm=true.
- collect_matching_items: use vanilla PICKUP_ALL with a non-empty cursor and empty anchor.

The terrain survey is read-only. It uses the same collision-shape table as navigation, so slabs report their actual fractional surface height. Climbability is reported separately from collision kind (for example, a ladder can be solid and climbable). Unloaded chunks remain Unknown with no floor; they are never guessed to be air. The caller decides whether to jump, bridge, detour or wait.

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
