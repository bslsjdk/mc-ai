# mcagent-agent

The agent-facing orchestration layer for the Vanilla 1.21.1 Rust client.

This crate depends on the core runtime, independent navigation engine, and the
ClientWorld adapter. It does not own a second packet reader or duplicate player,
inventory, recipe, or world state.

## Current tool surface

Player, navigation, mining, search, and placement:
- observe: player position, health, game mode, selected slot, local sprint/sneak flags, inventory snapshot, navigation task, and mining task. Movement flags are the client's last requested state, not a server acknowledgement.
- survey_terrain: inspect loaded terrain columns, true surface heights, pits, steps, climbable blocks, liquids, hazards, and unknown chunks (default radius 3, maximum 8).
- find_blocks: search up to 16 named Vanilla 1.21.1 block types in a bounded loaded-world volume; exact coordinates are returned nearest-first.
- raycast_target: read the current camera ray against vanilla block OUTLINE shapes, returning the first hit point and face; checks both hands and never sends an interaction packet.
- look_at_block: turn the local view toward the centre of a loaded block using the current synchronized player pose and eye height.
- navigate_to: start a route to a feet-block coordinate.
- cancel_navigation: stop the active route.
- select_hotbar_slot: select a vanilla hotbar slot.
- set_player_movement_state: request Vanilla start/stop sprint and sneak actions without moving; idempotent when unchanged and rejected while navigation/mining owns movement.
- start_mining_block: start vanilla block breaking for a loaded target within reach.
- cancel_mining_block: send vanilla ABORT_DESTROY_BLOCK for the active target.
- interact_block: right-click a loaded block (buttons, levers, doors, containers and stations) with either hand after face-hit/reach validation.
- interact_entity: right-click a tracked entity using Vanilla's normal interaction form.
- interact_entity_at: right-click a tracked entity at a specific part using the host raycast hit offset from the entity origin; required for part-sensitive entities such as armor stands.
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

`set_player_movement_state` uses the ordinary Vanilla sprint/sneak entity-action transitions. It changes only movement flags, not position or velocity, and cannot run while navigation or mining is active. `observe` reports these flags from the local movement tracker; the result is not a server acknowledgement.

The host should call AgentSession::tick() once per client player tick. It advances
the active navigation or mining state machine; do not invoke it at LLM tool-call
frequency. Mining requires a synchronized game mode and player position, a loaded
known block, the current eye block for water-speed calculation, and an in-range
target. Survival and Creative are supported. Adventure is rejected until
CanBreak item predicates are modelled, and Spectator is rejected. Use `raycast_target` to obtain a current outline hit before passing its block
coordinates and face to `start_mining_block`. The mining operation still checks
reach and loaded block state independently; the server remains authoritative for
whether the block actually breaks.

Inventory:
- inventory_status: inspect player slots, hotbar, offhand, active container, cursor,
- close_container: close the active container only when the cursor is empty; local window state is cleared after the close packet is written because Vanilla does not echo client-initiated closes.
  pending action IDs, and drain action reconciliation events.
- pickup_inventory_slot: use ordinary Vanilla left/right-click pickup on a visible ScreenHandler slot; outside-window clicks are rejected.
- quick_move_inventory_slot: use the active vanilla ScreenHandler shift-click route.
- move_inventory_to_hotbar: move a stack only into an empty hotbar slot.
- swap_inventory_with_hotbar: explicit number-key swap, including occupied slots.
- crafter_status: inspect the active Crafter's nine enabled-slot flags and triggered state from synchronized server properties.
- set_crafter_slot_enabled: enable or disable one empty Crafter input slot; server property updates remain authoritative.
- drop_one_inventory_item: drop one item.
- drop_inventory_stack: drop a full stack and requires confirm=true.
- collect_matching_items: use vanilla PICKUP_ALL with a non-empty cursor and empty anchor.

The terrain survey is read-only. It uses the same collision-shape table as navigation, so slabs report their actual fractional surface height. Climbability is reported separately from collision kind (for example, a ladder can be solid and climbable). Unloaded chunks remain Unknown with no floor; they are never guessed to be air. The caller decides whether to jump, bridge, detour or wait.

The named block search uses the pinned Vanilla 1.21.1 block-state ranges, accepts names such as
`oak_log` or `minecraft:oak_log`, and rejects unknown/modded names instead of guessing.
Its horizontal radius is limited to 0..=12, vertical offsets must span at most 16 blocks,
and the query is capped at 10,625 cells with at most 64 returned matches. Unloaded cells
are skipped and counted separately: `known_cells`, `unknown_cells`, and `complete` tell
the caller whether a zero-match result covers the full requested volume or only its loaded
part. Results are nearest-first, and the operation sends no movement or interaction packets.
It supplies target coordinates for the Agent to reason about; it does not select a face,
perform a camera raycast, navigate, or mine automatically.

`look_at_block` computes Vanilla 1.21.1 yaw/pitch from the player's current eye anchor
and the target block centre. It reads pose metadata (tracked-data index 6) so standing,
crouching, swimming/fall-flying/spin-attack and sleeping use their corresponding eye
heights. The operation emits only the normal player look movement packet when rotation
changes. It does not test outline-shape visibility, prove line of sight, or return a
clicked face/hit point. Use `raycast_target` as a separate read-only step to
obtain the actual outline hit. It is rejected while navigation or mining tasks are active.

`raycast_target` traces the current camera ray through the generated Vanilla 1.21.1
OUTLINE table, using the synchronized pose eye height and both held-item IDs. It
returns a block, hit point, face and distance, or a complete miss. The query is
read-only and does not rotate the camera or send a click. It requires a complete
player-inventory sync because held-item context affects some vanilla outlines.
Fluid shapes are excluded. Out-of-cell outlines are tested against a bounded
3x3x3 neighbourhood using generated per-axis extension bounds and exact AABB
intersections, including positional offsets. An unloaded candidate cell that
could affect the ray, or a state requiring world-dependent or interaction-shape
context, still fails closed; collision boxes are never used as substitutes.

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
