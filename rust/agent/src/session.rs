//! Stateful tool dispatch and navigation orchestration.

use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicI64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use mcagent_core::{
    player::{
        interaction::{
            BlockPos, BlockUse, EntityInteraction, Face, Hand, ItemUse, MiningMode, MiningUpdate,
        },
        inventory::{
            ItemStack, SlotClickAction, is_vanilla_item_id, vanilla_item_id, vanilla_item_name,
        },
        inventory_runtime::{
            InventoryActionEvent, InventoryActionInvalidation, InventoryActionResolution,
            InventoryRuntime,
        },
        movement::MovementSample,
        state::GameMode,
    },
    recipe_runtime::{CraftingRecipe, RecipeRuntime},
    runtime::{ClientPacketUpdate, ClientRuntime, ClientRuntimeError},
    world::{registry::RegistryStore, state::BlockPosition as WorldBlockPosition},
};
use mcagent_nav::{
    BlockTable, BlockView, Bounds, Column, ColumnKind, OutlineTable, Physics, Pilot, PilotConfig,
    PilotStep, RayFace, RaycastOptions, TickInput,
    astar::{MovementState, NavOptions, Navigator, Node, PathError},
    bridge::SourceView,
    exec::{Executor, ExecutorConfig, Step},
    find_ranges_with_stats,
};
use mcagent_nav_client::ClientWorldSource;
use serde_json::{Value, json};
use thiserror::Error;

/// Why one course leg could not produce a next node.
///
/// The distinction matters: `OutOfTime` is a statement about this attempt only,
/// while `Unreachable` is a statement about the world. Collapsing them would let
/// a slow planner masquerade as an impassable course, which is the class of
/// silent lie this project refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LegError {
    /// The wall-clock budget ran out. Retry; nothing is known about reachability.
    OutOfTime,
    /// The planner finished and there is genuinely no route (or no standing aim).
    Unreachable(String),
}

/// The vanilla death screen waits 1.5 s before its respawn button becomes
/// usable; the headless session mirrors that delay before asking the server
/// to respawn a player whose synchronized health has reached zero.
const RESPAWN_DELAY: std::time::Duration = std::time::Duration::from_millis(1500);

/// Vanilla 1.21.1 crafting-table ScreenHandler: result 0, input 1..=9, main
/// inventory 10..=36, hotbar 37..=45.
const CRAFTING_MENU_SLOTS: usize = 46;

/// Upper bound on how many result items one craft_item request may ask for.
const MAX_CRAFTING_COUNT: u32 = 1024;

/// Upper bound on clicks one crafting task may issue. A server that keeps
/// refusing the plan must fail loudly instead of spinning the tick loop.
const MAX_CRAFTING_CLICKS: u32 = 512;

/// Minimum wall-clock gap between two crafting clicks. Vanilla validates every
/// click against the ScreenHandler state id, so the host must have a chance to
/// drain the server's slot updates between packets.
const CRAFTING_CLICK_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

/// Longest wait for a click's predicted slots to be reconciled before the task
/// proceeds anyway. Protocol 767 has no per-click acknowledgement and stays
/// silent when the server agrees with the prediction, so this wait is bounded.
const CRAFTING_RECONCILE_WAIT: std::time::Duration = std::time::Duration::from_millis(1200);

/// If no click has been issued for this long the task is stuck (for example
/// the server never recomputed the result slot) and fails loudly.
const CRAFTING_STALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether a dead player should now send the vanilla `perform_respawn`
/// client command. Pure, so the arming and retry timing can be unit tested
/// without a live server.
fn respawn_request_due(
    health: Option<f32>,
    dead_since: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    let dead = health.is_some_and(|health| health <= 0.0);
    let armed = dead_since.is_some_and(|since| now.duration_since(since) >= RESPAWN_DELAY);
    dead && armed
}

/// Choose the next single Click Container for an armed crafting task.
///
/// Pure over the live window and recipe snapshot, so the state machine can be
/// unit tested without a server. Ingredient placement uses right-click to put
/// exactly one item in a cell; the server's result slot stays authoritative.
fn plan_crafting_click(
    inventory: &InventoryRuntime,
    recipes: &RecipeRuntime,
    task: &CraftingTask,
    remaining_crafts: u32,
) -> CraftingClick {
    let Some(slots) = crafting_window_slots(inventory, task.window_id) else {
        return CraftingClick::Fail("crafting_window_unavailable");
    };
    if slots.len() != CRAFTING_MENU_SLOTS {
        return CraftingClick::Fail("crafting_window_layout");
    }
    let cursor = inventory.cursor();
    if !cursor.is_empty() {
        if cursor.item_id == task.result_item_id {
            let (inventory_start, inventory_end) = crafting_inventory_bounds(task.window_id);
            for (slot, stack) in slots
                .iter()
                .enumerate()
                .take(inventory_end)
                .skip(inventory_start)
            {
                let room = if stack.is_empty() {
                    64
                } else if stack.item_id == cursor.item_id {
                    stack.max_count - stack.count
                } else {
                    0
                };
                if room >= cursor.count {
                    return CraftingClick::ClickSlot(slot as i16);
                }
            }
            return CraftingClick::Fail("output_inventory_full");
        }
        // Carried ingredient: put one item into the first planned cell that
        // still needs items. Preserve the cursor stack for other cells/crafts.
        for (cell, planned) in task.cell_items.iter().enumerate() {
            if planned != &Some(cursor.item_id) {
                continue;
            }
            let Some(slot) = crafting_grid_slot(task.window_id, cell) else {
                continue;
            };
            let target = &slots[slot];
            if target.is_empty() || target.item_id == cursor.item_id {
                let wanted = remaining_crafts.min(target.max_count.max(1) as u32) as i32;
                if target.count < wanted {
                    return CraftingClick::PlaceCraftingItem(slot as i16);
                }
            }
        }
        // Nothing more is needed in the grid: park the rest in the inventory.
        let (inventory_start, inventory_end) = crafting_inventory_bounds(task.window_id);
        for (slot, stack) in slots
            .iter()
            .enumerate()
            .take(inventory_end)
            .skip(inventory_start)
        {
            if stack.is_empty()
                || (stack.item_id == cursor.item_id
                    && stack.count + cursor.count <= stack.max_count)
            {
                return CraftingClick::ClickSlot(slot as i16);
            }
        }
        return CraftingClick::Fail("carried_item_no_room");
    }

    let grid = crafting_grid_snapshot(slots, task.window_id);
    let matches = recipes.matching_crafting_recipes(&grid);
    let grid_ready = matches.len() == 1
        && matches[0].result().item_id == task.result_item_id
        && !slots[0].is_empty();
    if grid_ready {
        return CraftingClick::CraftResult;
    }

    // Refill the first planned cell that still needs items.
    for (cell, planned) in task.cell_items.iter().enumerate() {
        let Some(item_id) = planned else { continue };
        let Some(slot) = crafting_grid_slot(task.window_id, cell) else {
            return CraftingClick::Fail("recipe_does_not_fit_player_grid");
        };
        let target = &slots[slot];
        if !target.is_empty() && target.item_id != *item_id {
            return CraftingClick::Fail("unexpected_grid_item");
        }
        let wanted = remaining_crafts.min(target.max_count.max(1) as u32) as i32;
        if target.count >= wanted {
            continue;
        }
        let (inventory_start, inventory_end) = crafting_inventory_bounds(task.window_id);
        for (slot, stack) in slots
            .iter()
            .enumerate()
            .take(inventory_end)
            .skip(inventory_start)
        {
            if stack.item_id == *item_id && stack.count > 0 {
                return CraftingClick::ClickSlot(slot as i16);
            }
        }
        return CraftingClick::Fail("missing_ingredient");
    }

    if matches.len() == 1 {
        // Grid matches, but the server has not recomputed the result yet.
        return CraftingClick::Wait;
    }
    CraftingClick::Fail("grid_mismatch")
}

fn crafting_window_slots(inventory: &InventoryRuntime, window_id: u8) -> Option<&[ItemStack]> {
    if window_id == 0 {
        Some(inventory.player_screen_slots())
    } else {
        inventory
            .window(window_id)
            .map(|window| window.container.slots.as_slice())
    }
}

fn crafting_inventory_bounds(window_id: u8) -> (usize, usize) {
    if window_id == 0 {
        // Window 0: main inventory 9..35 and hotbar 36..44. Keep armor,
        // crafting inputs and offhand out of ingredient/output routing.
        (9, 45)
    } else {
        // Crafting-table screen: player inventory 10..45.
        (10, CRAFTING_MENU_SLOTS)
    }
}

fn crafting_grid_slot(window_id: u8, cell: usize) -> Option<usize> {
    if window_id == 0 {
        match cell {
            0 => Some(1),
            1 => Some(2),
            3 => Some(3),
            4 => Some(4),
            _ => None,
        }
    } else if cell < 9 {
        Some(cell + 1)
    } else {
        None
    }
}

fn crafting_grid_snapshot(slots: &[ItemStack], window_id: u8) -> Vec<ItemStack> {
    let mut grid = vec![ItemStack::empty(); 9];
    for (cell, stack) in grid.iter_mut().enumerate() {
        if let Some(slot) = crafting_grid_slot(window_id, cell)
            && let Some(source) = slots.get(slot)
        {
            *stack = source.clone();
        }
    }
    grid
}

fn player_crafting_placement(
    recipe: &CraftingRecipe,
    placement: Vec<Vec<i32>>,
) -> Option<Vec<Vec<i32>>> {
    const PLAYER_GRID_CELLS: [usize; 4] = [0, 1, 3, 4];
    let fits_as_is = placement
        .iter()
        .enumerate()
        .all(|(cell, ingredients)| ingredients.is_empty() || PLAYER_GRID_CELLS.contains(&cell));
    if fits_as_is {
        return Some(placement);
    }

    // Shapeless recipes are initially laid out across the 3x3 grid. Pack up
    // to four ingredients into the 2x2 cells, then ask the recipe itself to
    // validate the candidate so a shaped 3x3 recipe is never mis-arranged.
    let ingredients: Vec<Vec<i32>> = placement
        .into_iter()
        .filter(|cell| !cell.is_empty())
        .collect();
    if ingredients.len() > PLAYER_GRID_CELLS.len() {
        return None;
    }
    let mut candidate = vec![Vec::new(); 9];
    let mut preview = vec![ItemStack::empty(); 9];
    for (cell, ingredient) in PLAYER_GRID_CELLS.into_iter().zip(ingredients) {
        let item_id = *ingredient.first()?;
        preview[cell].item_id = item_id;
        preview[cell].count = 1;
        candidate[cell] = ingredient;
    }
    recipe.matches_grid(&preview).then_some(candidate)
}

/// Errors at the agent/runtime boundary.
#[derive(Debug, Error)]
pub enum AgentError {
    #[error(transparent)]
    Runtime(#[from] ClientRuntimeError),
    #[error("failed to compile the embedded 1.21.1 block table: {0}")]
    BlockTable(String),
    #[error("failed to compile the embedded 1.21.1 outline table: {0}")]
    OutlineTable(String),
    #[error("vanilla outline raycast failed: {0}")]
    BlockRaycast(String),
    #[error("block raycast inventory context unavailable: {0}")]
    RaycastInventoryUnavailable(String),
    #[error("held item ID {0} exceeds the supported Vanilla outline registry range")]
    RaycastItemIdOutOfRange(i32),
    #[error("tool argument '{0}' is missing or is not a valid integer")]
    InvalidIntegerArgument(&'static str),
    #[error(
        "tool argument 'waypoints' must be a non-empty array of at most {max} feet-block {{x,y,z}} objects, got {got}"
    )]
    InvalidRouteWaypoints { got: usize, max: usize },
    #[error("course leg must be 1..=8 blocks, got {0}")]
    InvalidCourseLeg(i32),
    #[error(
        "course destination ({x},{y},{z}) has no standable cell within {radius} blocks of loaded terrain"
    )]
    CourseGoalNotStanding { x: i32, y: i32, z: i32, radius: i32 },
    #[error("tool argument '{0}' is missing or is not a supported string")]
    InvalidStringArgument(&'static str),
    #[error("tool argument '{0}' is missing or is not a finite number")]
    InvalidNumberArgument(&'static str),
    #[error("tool argument '{0}' is missing or is not a boolean")]
    InvalidBooleanArgument(&'static str),
    #[error("inventory pickup slot must be a visible slot index >= 0, got {0}")]
    InvalidInventoryPickupSlot(i16),
    #[error("inventory pickup button must be 0 (left) or 1 (right), got {0}")]
    InvalidInventoryPickupButton(i32),
    #[error("inventory pickup is unavailable in spectator or unknown game mode")]
    UnsupportedInventoryPickupGameMode,
    #[error("Crafter input slot must be in 0..=8, got {0}")]
    InvalidCrafterSlot(i32),
    #[error("Crafter input slot {0} has not synchronized its enabled property yet")]
    CrafterSlotStateUnavailable(u8),
    #[error("hotbar slot must be in 0..=8, got {0}")]
    InvalidHotbarSlot(i32),
    #[error("unknown agent tool: {0}")]
    UnknownTool(String),
    #[error("the local player has no initialized position sample yet")]
    PlayerPositionUnavailable,
    #[error("the client has not joined a dimension yet")]
    WorldUnavailable,
    #[error("navigation physics produced a non-finite sample")]
    InvalidPhysicsState,
    #[error("navigation is unavailable while riding an entity")]
    MountedUnsupported,
    #[error("navigation is unavailable while the player is flying")]
    FlyingUnsupported,
    #[error("navigation requires the locally controlled camera player")]
    NotCameraPlayer,
    #[error("dropping a full stack requires confirm=true")]
    DestructiveActionNotConfirmed,
    #[error("the server has not synchronized the player's game mode")]
    GameModeUnavailable,
    #[error("automatic mining is not enabled for game mode {0}")]
    UnsupportedMiningGameMode(String),
    #[error("mining requires a loaded target block")]
    MiningTargetUnavailable,
    #[error("the target block is air")]
    MiningTargetIsAir,
    #[error("the target block is unbreakable")]
    MiningTargetUnbreakable,
    #[error("the player's eye block is not loaded; mining speed cannot be determined safely")]
    MiningEyeBlockUnavailable,
    #[error("world query failed: {0}")]
    WorldQuery(String),
    #[error("mining target is outside interaction range: {distance:.3} > {reach:.3}")]
    MiningTargetOutOfReach { distance: f64, reach: f64 },
    #[error("no reachable standable position is within mining reach: {0}")]
    MiningApproachUnavailable(String),
    #[error("navigation and mining cannot run simultaneously in this client tick loop")]
    ConflictingWorldTasks,
    #[error("player movement state cannot be changed while navigation or mining is active")]
    MovementStateConflictsWithActiveTask,
    #[error("placement requires a complete synchronized player inventory")]
    PlacementInventoryUnavailable,
    #[error("the selected main-hand slot is empty")]
    PlacementHandEmpty,
    #[error("the selected item {0} has no verified single-state Vanilla 1.21.1 block mapping")]
    UnsupportedPlacementItem(String),
    #[error("the clicked block is not loaded")]
    PlacementClickedBlockUnavailable,
    #[error("the clicked position is air")]
    PlacementClickedBlockIsAir,
    #[error("entity target {0} is not present in the current synchronized entity table")]
    EntityTargetUnavailable(i32),
    #[error("entity target {0} is not a synchronized dropped item")]
    ItemEntityUnavailable(i32),
    #[error("the local player cannot interact with its own entity")]
    EntityTargetIsSelf,
    #[error("entity target is outside interaction reach: {distance:.3} >= {reach:.3}")]
    EntityInteractionOutOfReach { distance: f64, reach: f64 },
    #[error("entity interaction requires survival, creative or adventure mode")]
    UnsupportedEntityInteractionGameMode,
    #[error("entity interaction hit offset must contain only finite coordinates")]
    InvalidEntityInteractionHit,
    #[error("offhand swap requires survival, creative or adventure mode")]
    UnsupportedOffhandSwapGameMode,
    #[error("the server has not synchronized the complete player inventory")]
    PlayerInventoryUnavailable,
    #[error("the synchronized entity interaction range is invalid")]
    InvalidEntityInteractionRange,
    #[error("the target block cell is not geometrically placeable: {0}")]
    PlacementRefused(String),
    #[error("the hit cursor is outside the clicked face or does not match that face")]
    InvalidPlacementHit,
    #[error("terrain survey radius must be between 0 and 8, got {0}")]
    InvalidSurveyRadius(i32),
    #[error("the placement hit point is outside interaction reach: {distance:.3} > {reach:.3}")]
    PlacementOutOfReach { distance: f64, reach: f64 },
    #[error(
        "the block interaction hit point is outside interaction reach: {distance:.3} > {reach:.3}"
    )]
    BlockInteractionOutOfReach { distance: f64, reach: f64 },
    #[error("placement coordinate overflow")]
    PlacementCoordinateOverflow,
    #[error("blocks must be a non-empty array of at most 16 vanilla block names")]
    InvalidBlockNames,
    #[error("unknown Vanilla 1.21.1 block name: {0}")]
    UnknownVanillaBlockName(String),
    #[error("block search radius must be between 0 and 12, got {0}")]
    InvalidBlockSearchRadius(i32),
    #[error("block search vertical offsets must be ordered, within -16..=16, and span at most 16")]
    InvalidBlockSearchVerticalRange,
    #[error("block search result limit must be between 1 and 64, got {0}")]
    InvalidBlockSearchLimit(i32),
    #[error("block search coordinates overflow the world coordinate range")]
    BlockSearchCoordinateOverflow,
    #[error("block search volume is too large: {0} cells")]
    BlockSearchVolumeTooLarge(u64),
    #[error("look_at_block requires an already loaded target block")]
    LookTargetUnavailable,
    #[error("look_at_block cannot target air")]
    LookTargetIsAir,
    #[error("the local player's synchronized pose metadata is not a valid integer")]
    InvalidPlayerPoseMetadata,
    #[error("the local player's synchronized pose is unsupported: {0}")]
    UnsupportedPlayerPose(i64),
    #[error("look target coincides with the player's eye position")]
    LookTargetCoincident,
    #[error("look target or player eye position is non-finite")]
    InvalidLookCoordinates,
    #[error("crafting requires a synchronized player inventory or an open vanilla crafting table")]
    CraftingWindowUnavailable,
    #[error("recipe {0} does not fit the player's 2x2 crafting grid")]
    CraftingRecipeDoesNotFitPlayerGrid(String),
    #[error("the server has not synchronized crafting recipes yet")]
    CraftingKnowledgeUnavailable,
    #[error("crafting is unavailable in spectator or unknown game mode")]
    UnsupportedCraftingGameMode,
    #[error("crafting requires an empty carried cursor stack")]
    CraftingCursorNotEmpty,
    #[error("unknown item name for crafting: {0}")]
    UnknownCraftingItem(String),
    #[error("no crafting recipe produces {0}")]
    NoCraftingRecipeForItem(String),
    #[error("unknown crafting recipe id: {0}")]
    UnknownCraftingRecipe(String),
    #[error("several recipes produce this item; pass recipe: {0}")]
    AmbiguousCraftingRecipe(String),
    #[error("insufficient ingredients for crafting recipe {0}")]
    CraftingIngredientsInsufficient(String),
    #[error("the crafting grid holds an item the plan does not expect")]
    CraftingGridOccupied,
    #[error("a crafting task is already active")]
    CraftingTaskActive,
    #[error("crafting count must be between 1 and {0}, got {1}")]
    InvalidCraftingCount(u32, i64),
    #[error("crafting requires stopping navigation or mining first")]
    CraftingConflictsWithWorldTask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChatPacket {
    Command(String),
    Message(String),
}

/// Match the vanilla packet split: slash-prefixed input is a command; all
/// other input is ordinary chat. The protocol limit is 256 characters.
fn prepare_chat_packet(message: &str) -> Result<ChatPacket, AgentError> {
    if message.trim().is_empty() {
        return Err(AgentError::InvalidStringArgument("message"));
    }

    if let Some(command) = message.strip_prefix('/') {
        let command = command.trim_start_matches('/');
        if command.trim().is_empty() {
            return Err(AgentError::InvalidStringArgument("message"));
        }
        Ok(ChatPacket::Command(command.chars().take(256).collect()))
    } else {
        Ok(ChatPacket::Message(message.chars().take(256).collect()))
    }
}

/// Build the vanilla 1.21.1 unsigned chat_message payload. The fixed-size
/// acknowledgement buffer is exactly three bytes; a null signature is valid
/// when the test server has secure-profile enforcement disabled.
fn unsigned_chat_message_payload(message: &str, timestamp: i64, salt: i64) -> Value {
    json!({
        "message": message,
        "timestamp": timestamp,
        "salt": salt,
        "signature": null,
        "offset": 0,
        "acknowledged": [0, 0, 0]
    })
}

static CHAT_SALT_SEQUENCE: AtomicI64 = AtomicI64::new(0);

/// Return a wall-clock millisecond timestamp and a process-unique increasing
/// salt. This mirrors the reference client's timestamp/salt pair while also
/// ensuring two calls in the same clock tick do not reuse a salt.
fn next_chat_timestamp_and_salt() -> (i64, i64) {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let timestamp = elapsed.as_millis().min(i64::MAX as u128) as i64;
    let wall_salt = elapsed.as_nanos().min(i64::MAX as u128) as i64;

    let mut previous = CHAT_SALT_SEQUENCE.load(Ordering::Relaxed);
    let salt = loop {
        let candidate = wall_salt.max(previous.saturating_add(1));
        match CHAT_SALT_SEQUENCE.compare_exchange_weak(
            previous,
            candidate,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break candidate,
            Err(actual) => previous = actual,
        }
    };

    (timestamp, salt)
}

const DEFAULT_BLOCK_SEARCH_RADIUS: i32 = 8;
const MAX_BLOCK_SEARCH_RADIUS: i32 = 12;
const MAX_BLOCK_SEARCH_Y_SPAN: i32 = 16;
const MAX_BLOCK_SEARCH_CELLS: u64 = 10_625;
const DEFAULT_BLOCK_SEARCH_LIMIT: usize = 32;
const MAX_BLOCK_SEARCH_LIMIT: usize = 64;

#[derive(Debug, Clone)]
struct NamedBlockRange {
    name: String,
    min_state_id: i32,
    max_state_id: i32,
}

#[derive(Debug, Clone)]
struct BlockSearchQuery {
    targets: Vec<NamedBlockRange>,
    radius: i32,
    y_min_offset: i32,
    y_max_offset: i32,
    limit: usize,
}

/// Upper bound on waypoints in a single auto-run route. A course longer than
/// this is a level-design problem, not a navigation problem, and an unbounded
/// list would let one call pin the tick loop forever.
const MAX_ROUTE_WAYPOINTS: usize = 512;

/// Default auto-advance leg length, in blocks. Six is short enough that a leg
/// is replanned from freshly streamed chunks every second or so, and long
/// enough that the bot is not re-planning every other tick.
const DEFAULT_COURSE_LEG: i32 = 6;

/// Consecutive auto-advance legs allowed to make no progress before a course
/// gives up. A detour around a wall costs one or two sideways legs; a run of
/// them means the route is circling the goal and will never arrive.
const MAX_COURSE_STALL_LEGS: u32 = 3;

struct NavigationTask {
    pilot: Pilot,
    goal: Node,
    /// Remaining waypoints for an auto-run route, consumed one at a time.
    /// Empty for a single-goal navigation. This is what lets the brain hand
    /// over a whole course once and let the bot run it without a tool call per
    /// waypoint: every tick that arrives switches to the next leg by itself.
    route: std::collections::VecDeque<Node>,
    /// Final destination of an auto-advancing course. While this is set, every
    /// arrival plans the next short leg toward it instead of stopping, so a long
    /// walk costs one tool call rather than one per segment. The bot still makes
    /// no decisions: the caller named the destination, the tick loop only keeps
    /// walking toward it.
    final_goal: Option<Node>,
    /// Longest auto-advance leg, in blocks. Kept small because each leg is a
    /// separate plan on live chunks: a short leg is replanned cheaply and
    /// survives terrain the longer plan could not see.
    leg_blocks: i32,
    /// Consecutive auto-advance legs that did not get closer to `final_goal`.
    /// Going around a wall can legitimately cost a sideways leg, but a run of
    /// them means the course is orbiting and should stop and say so rather than
    /// walk in circles until the server kills the bot.
    course_stall: u32,
}

#[derive(Debug, Clone, Copy)]
struct MiningTask {
    position: BlockPos,
    face: Face,
    progress: f32,
}

/// A validated target waiting for the navigation pilot to enter interaction reach.
#[derive(Debug, Clone, Copy)]
struct PendingMiningTask {
    position: BlockPos,
}

/// One in-flight high-level crafting request.
///
/// The task issues at most one Click Container per client tick: Vanilla checks
/// every click against the ScreenHandler's current state id, so the host must
/// drain the server's slot updates between clicks. Each tick derives its next
/// click from the live window instead of replaying a fixed script, which makes
/// server corrections self-healing.
#[derive(Debug, Clone)]
struct CraftingTask {
    recipe_id: String,
    result_item_id: i32,
    result_per_craft: i32,
    crafts_target: u32,
    /// Count of the result item in the 36 visible player slots when the task
    /// was armed; progress is the increase over this baseline.
    baseline_inventory_count: i32,
    window_id: u8,
    /// Planned item ID for each 3x3 recipe cell, row-major. For window 0,
    /// cells 0, 1, 3 and 4 map to the player's 2x2 crafting slots 1..=4.
    cell_items: [Option<i32>; 9],
    clicks: u32,
    last_click_at: Option<std::time::Instant>,
}

/// The next single Click Container a crafting task should issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CraftingClick {
    /// Left-click the result slot: takes exactly one craft's output onto the
    /// cursor. A shift-click would repeat until inputs run out and overshoot
    /// the requested count, so the task never uses it.
    CraftResult,
    /// Ordinary left-click pickup on a visible slot. With an empty cursor it
    /// picks the stack up; with a carried stack it places or merges it.
    ClickSlot(i16),
    /// Right-click one ingredient into a planned crafting cell.
    PlaceCraftingItem(i16),
    Wait,
    Fail(&'static str),
}

/// One ordered client session plus its current agent navigation task.
///
/// next_update remains the only inbound reader. Tool calls never consume packets
/// behind the host's back; the host must keep forwarding updates and handling
/// vanilla control packets such as keep-alives, cookies and resource packs.
pub struct AgentSession {
    runtime: ClientRuntime,
    block_table: BlockTable,
    navigation: Option<NavigationTask>,
    navigation_ticks: u64,
    mining: Option<MiningTask>,
    pending_mining: Option<PendingMiningTask>,
    /// When the synchronized health first read as zero, so the session can ask
    /// the server to respawn after the vanilla death-screen delay.
    dead_since: Option<std::time::Instant>,
    /// High-level crafting request driven one click per tick.
    crafting: Option<CraftingTask>,
    /// Preserve done/failed until a new request so health polling cannot miss
    /// the terminal tick.
    last_crafting_status: Option<Value>,
}

impl AgentSession {
    pub fn new(runtime: ClientRuntime) -> Result<Self, AgentError> {
        let block_table = BlockTable::builtin().map_err(AgentError::BlockTable)?;
        Ok(Self {
            runtime,
            block_table,
            navigation: None,
            navigation_ticks: 0,
            mining: None,
            pending_mining: None,
            dead_since: None,
            crafting: None,
            last_crafting_status: None,
        })
    }

    #[inline]
    pub fn runtime(&self) -> &ClientRuntime {
        &self.runtime
    }

    #[inline]
    pub fn runtime_mut(&mut self) -> &mut ClientRuntime {
        &mut self.runtime
    }

    /// Receive exactly one packet. A position correction rebases the active
    /// Pilot; a dimension change cancels the route because it belongs to the
    /// previous world.
    pub async fn next_update(&mut self) -> Result<Option<ClientPacketUpdate>, AgentError> {
        let update = self.runtime.next_update().await?;
        if let Some(packet) = update.as_ref() {
            if packet.position_correction.is_some()
                && let Some(task) = self.navigation.as_mut()
            {
                task.pilot.invalidate();
            }
            if matches!(packet.packet.name.as_deref(), Some("login" | "respawn")) {
                self.navigation = None;
                self.mining = None;
                self.pending_mining = None;
                self.crafting = None;
                self.last_crafting_status = None;
            }
        }
        Ok(update)
    }

    /// Preview a physically verified route from the current authoritative pose.
    ///
    /// This is read-only: it sends no movement packets and does not replace the
    /// active task. The returned raw path nodes can be used to build route
    /// waypoints that share the planner's collision/loaded-world proof.
    fn preview_navigation(&self, goal: Node, budget_ms: u64) -> Result<Value, AgentError> {
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        if self.mining.is_some() || self.pending_mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }

        let kinematics = self.runtime.kinematics();
        let movement = kinematics.movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            return Err(AgentError::FlyingUnsupported);
        }

        let position = [movement.x, movement.y, movement.z];
        let velocity = [
            movement.velocity_x,
            kinematics.velocity_y,
            movement.velocity_z,
        ];
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        // Position corrections acknowledge with onGround=false even when the
        // corrected feet are already supported by a loaded floor. Match Pilot's
        // grounded-state normalization so previews and execution use the same
        // initial physics state.
        let on_ground =
            movement.on_ground || Physics::new(&view, &self.block_table).supported(position);
        let initial = MovementState::new(position, velocity, on_ground);
        let options = NavOptions {
            time_budget: Some(std::time::Duration::from_millis(budget_ms)),
            smooth_paths: false,
            ..NavOptions::default()
        };
        let mut navigator = Navigator::with_options(&view, &self.block_table, options);

        match navigator.find_path_from_state(initial, goal) {
            Ok(path) => {
                let edges = path
                    .edges
                    .iter()
                    .enumerate()
                    .map(|(index, edge)| {
                        json!({
                            "from": path.nodes.get(index).copied().map(node_json),
                            "to": node_json(edge.to),
                            "yaw": edge.yaw,
                            "jump": edge.jump,
                            "sprint": edge.sprint,
                            "cost_ticks": edge.ticks,
                            "duration_ticks": edge.duration,
                            "airborne": edge.airborne,
                            "exact": edge.exact,
                            "air_turn": edge.air_turn,
                            "plan": {
                                "sprint": edge.plan().sprint,
                                "jumps": edge.plan().jumps,
                                "run_up": edge.plan().run_up,
                                "air_yaw": edge.plan().air_yaw
                            },
                            "exact_input_ticks": path.exact_inputs.get(&index).map(Vec::len)
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({
                    "status": "reachable",
                    "goal": node_json(goal),
                    "start_state": {
                        "position": initial.position,
                        "velocity": initial.velocity,
                        "on_ground": initial.on_ground
                    },
                    "nodes": path.nodes.iter().copied().map(node_json).collect::<Vec<_>>(),
                    "edges": edges,
                    "ticks": path.ticks,
                    "expanded": path.expanded,
                    "edge_count": path.edges.len(),
                    "horizontal_length": path.horizontal_length(),
                    "smoothed": false
                }))
            }
            Err(PathError::TimedOut {
                expanded,
                elapsed_ms,
            }) => Ok(json!({
                "status": "planning",
                "goal": node_json(goal),
                "expanded": expanded,
                "elapsed_ms": elapsed_ms,
                "budget_ms": budget_ms
            })),
            Err(error) => Ok(json!({
                "status": "unreachable",
                "goal": node_json(goal),
                "error": error.to_string()
            })),
        }
    }

    /// Preview a complete ordered route, carrying exact simulated kinematics
    /// from each executor segment into the next planning query.
    ///
    /// Unlike previewing one A* path, this models the route runner's hand-off:
    /// every waypoint gets a fresh state-aware search from the continuous
    /// position/velocity produced by replaying the preceding segment.
    fn preview_route(&self, waypoints: &[Node], budget_ms: u64) -> Result<Value, AgentError> {
        if waypoints.is_empty() || waypoints.len() > MAX_ROUTE_WAYPOINTS {
            return Err(AgentError::InvalidRouteWaypoints {
                got: waypoints.len(),
                max: MAX_ROUTE_WAYPOINTS,
            });
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        if self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }

        let kinematics = self.runtime.kinematics();
        let movement = kinematics.movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            return Err(AgentError::FlyingUnsupported);
        }

        let position = [movement.x, movement.y, movement.z];
        let velocity = [
            movement.velocity_x,
            kinematics.velocity_y,
            movement.velocity_z,
        ];
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let on_ground =
            movement.on_ground || Physics::new(&view, &self.block_table).supported(position);
        let mut state = MovementState::new(position, velocity, on_ground);
        let options = NavOptions {
            time_budget: Some(std::time::Duration::from_millis(budget_ms)),
            // Match Pilot::plan exactly: real route execution smooths verified
            // prefixes, so the preview must carry the resulting endpoint and
            // velocity into the next leg rather than replaying unsmoothed edges.
            ..NavOptions::default()
        };
        let mut legs = Vec::with_capacity(waypoints.len());
        let mut total_ticks = 0_u64;
        let mut total_expanded = 0_usize;

        for (index, goal) in waypoints.iter().copied().enumerate() {
            // Match Pilot::plan: every route leg gets a fresh Navigator and
            // cold standability/movement caches. Sharing one instance here would
            // make later preview legs look cheaper than the real daemon, which
            // constructs a new Navigator after each waypoint hand-off.
            let mut navigator = Navigator::with_options(&view, &self.block_table, options.clone());
            let path = match navigator.find_path_from_state(state, goal) {
                Ok(path) => path,
                Err(PathError::TimedOut {
                    expanded,
                    elapsed_ms,
                }) => {
                    return Ok(json!({
                        "status": "planning",
                        "failed_leg": index,
                        "goal": node_json(goal),
                        "expanded": expanded,
                        "elapsed_ms": elapsed_ms,
                        "budget_ms": budget_ms,
                        "completed_legs": legs
                    }));
                }
                Err(error) => {
                    return Ok(json!({
                        "status": "unreachable",
                        "failed_leg": index,
                        "goal": node_json(goal),
                        "error": error.to_string(),
                        "completed_legs": legs
                    }));
                }
            };

            let planned_ticks = path.ticks;
            let expanded = path.expanded;
            let duration = path
                .edges
                .iter()
                .map(|edge| edge.duration)
                .fold(0_u32, u32::saturating_add);
            // Leave bounded slack for executor arrival/stall accounting, but do
            // not allow a malformed path to turn this read-only preview into an
            // unbounded simulation.
            let tick_limit = duration.saturating_add(80).clamp(80, 2_000);
            let mut executor = Executor::start(
                ExecutorConfig::default(),
                path,
                state.position,
                state.on_ground,
            );
            executor.sync_authoritative_state(state.position, state.velocity, state.on_ground);

            let mut simulated_ticks = 0_u32;
            loop {
                match executor.step(&view, &self.block_table) {
                    Step::Move(_) => {
                        simulated_ticks = simulated_ticks.saturating_add(1);
                        if simulated_ticks > tick_limit {
                            return Ok(json!({
                                "status": "simulation_timeout",
                                "failed_leg": index,
                                "goal": node_json(goal),
                                "simulated_ticks": simulated_ticks,
                                "tick_limit": tick_limit,
                                "completed_legs": legs
                            }));
                        }
                    }
                    Step::EdgeDone { .. } => {}
                    Step::Arrived { at } => {
                        if at != goal {
                            return Ok(json!({
                                "status": "arrival_mismatch",
                                "failed_leg": index,
                                "goal": node_json(goal),
                                "arrived": node_json(at),
                                "completed_legs": legs
                            }));
                        }
                        break;
                    }
                    Step::Stuck { at, edge, ticks } => {
                        return Ok(json!({
                            "status": "stuck",
                            "failed_leg": index,
                            "goal": node_json(goal),
                            "at": node_json(at),
                            "edge": edge,
                            "ticks": ticks,
                            "completed_legs": legs
                        }));
                    }
                }
            }

            state = MovementState::new(
                executor.position(),
                executor.velocity(),
                executor.on_ground(),
            );
            total_ticks = total_ticks.saturating_add(u64::from(simulated_ticks));
            total_expanded = total_expanded.saturating_add(expanded);
            legs.push(json!({
                "goal": node_json(goal),
                "planned_ticks": planned_ticks,
                "simulated_ticks": simulated_ticks,
                "expanded": expanded,
                "end_position": state.position,
                "end_velocity": state.velocity,
                "on_ground": state.on_ground
            }));
        }

        Ok(json!({
            "status": "reachable",
            "legs": legs,
            "leg_count": waypoints.len(),
            "total_ticks": total_ticks,
            "total_expanded": total_expanded,
            "final_state": {
                "position": state.position,
                "velocity": state.velocity,
                "on_ground": state.on_ground
            }
        }))
    }

    /// Start a route to a feet-block coordinate. The planner reads live loaded
    /// chunks from ClientWorld and treats unknown/unloaded terrain as blocked.
    pub fn start_navigation(&mut self, goal: Node) -> Result<(), AgentError> {
        self.begin_navigation(goal, PilotConfig::default())
    }

    /// Approach a synchronized dropped item through any standable cell close
    /// enough for Vanilla to collect it. Item entities float at their own
    /// coordinates and can sit over air, so treating the entity coordinate as
    /// an exact feet-block goal often produces an accepted route that cannot
    /// be rooted by the navigator.
    pub fn start_navigation_to_item(&mut self, entity_id: i32) -> Result<Value, AgentError> {
        let store = self.runtime.state().entities().store();
        let Some(entity) = store.get(entity_id) else {
            return Err(AgentError::EntityTargetUnavailable(entity_id));
        };
        if entity.entity_type != mcagent_core::entity_runtime::VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID
            || entity.item_stack.as_ref().is_none_or(ItemStack::is_empty)
        {
            return Err(AgentError::ItemEntityUnavailable(entity_id));
        }
        let position = entity.transform.position;
        let stack = entity.item_stack.as_ref().expect("validated item stack");
        let stack_json = item_entity_stack_json(stack, self.runtime.state().world().registries());
        let goals = self.item_pickup_goals(position)?;
        let candidate_count = goals.len();
        let Some(goal) = goals.first().copied() else {
            return Err(AgentError::MiningApproachUnavailable(
                "no standable cell is within item pickup range".to_owned(),
            ));
        };

        // A short, bounded drop can be the only route into a shallow item
        // pocket. Permit up to eight blocks only while the synchronized health
        // snapshot leaves room for that fall; otherwise retain normal limits.
        let max_fall = if self
            .runtime
            .state()
            .player()
            .health()
            .is_some_and(|health| health >= 10.0)
        {
            8
        } else {
            NavOptions::default().max_fall
        };
        let config = PilotConfig {
            nav: NavOptions {
                max_fall,
                ..NavOptions::default()
            },
            ..PilotConfig::default()
        };
        self.begin_navigation_to_any(goals, config)?;
        Ok(json!({
            "status": "approaching_item",
            "entity_id": entity_id,
            "item_stack": stack_json,
            "item_position": position,
            "approach_goal": node_json(goal),
            "approach_goal_candidates": candidate_count,
            "goal_strategy": "reachable_standable_pickup_cells",
            "max_fall": max_fall,
            "follow_up": "keep calling tick() and next_update() until navigation completes, then verify pickup with inventory_status"
        }))
    }

    /// Find loaded, standable feet cells within the nearby pickup envelope of
    /// an item entity. Navigation still applies its hazard limit and a
    /// health-gated maximum fall; this only replaces the invalid exact
    /// entity-coordinate goal.
    fn item_pickup_goals(&self, position: [f64; 3]) -> Result<Vec<Node>, AgentError> {
        if !position.iter().all(|component| component.is_finite()) {
            return Err(AgentError::InvalidLookCoordinates);
        }
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let mut navigator = Navigator::new(&view, &self.block_table);
        let base = [
            position[0].floor(),
            position[1].floor(),
            position[2].floor(),
        ];
        if base
            .iter()
            .any(|value| *value < i32::MIN as f64 + 2.0 || *value > i32::MAX as f64 - 2.0)
        {
            return Err(AgentError::InvalidLookCoordinates);
        }

        let mut goals = Vec::new();
        for y_offset in -1..=1 {
            for z_offset in -1..=1 {
                for x_offset in -1..=1 {
                    let goal = Node::new(
                        base[0] as i32 + x_offset,
                        base[1] as i32 + y_offset,
                        base[2] as i32 + z_offset,
                    );
                    let dx = goal.x as f64 + 0.5 - position[0];
                    let dy = goal.y as f64 + 0.9 - position[1];
                    let dz = goal.z as f64 + 0.5 - position[2];
                    // The player can collect an item beside or slightly above
                    // the feet cell; reject farther cells to avoid a false
                    // "arrived" result that leaves the item behind.
                    if dx * dx + dz * dz > 1.5 * 1.5 || !(-0.8..=1.8).contains(&dy) {
                        continue;
                    }
                    if navigator.is_standable(goal) {
                        goals.push((dx * dx + dy * dy + dz * dz, goal));
                    }
                }
            }
        }
        goals.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(goals.into_iter().map(|(_, goal)| goal).collect())
    }

    /// Start navigation with the parkour profile: exact input-space jumps for
    /// gaps the named strategies cannot clear, a larger node budget, more
    /// expansions per tick, and planning that starts walking the verified
    /// prefix while the rest of the route is still being searched.
    ///
    /// One destination, one call. The pilot plans the whole route itself and
    /// only replans when the world disagrees (correction, stuck, respawn).
    pub fn start_navigation_parkour(&mut self, goal: Node) -> Result<(), AgentError> {
        let config = PilotConfig {
            goal_snap_radius: 0,
            // A single destination is planned in full before any movement.
            // `PathSearch` already survives across ticks, so there is no need
            // to walk a greedy partial prefix while the frontier expands:
            // the open-heap boundary is not guaranteed to be near the goal,
            // and walking it drops the player off the course, then every
            // reroot discards the frontier so `plans` never reaches 1.
            walk_while_planning: false,
            // A 200k-node frontier advanced 16 nodes per 50ms tick would need
            // ~12500 ticks to finish, longer than any live acceptance run.
            // The 60ms slice budget still bounds work inside one tick.
            expansions_per_tick: 128,
            max_replans: 128,
            nav: NavOptions {
                // Named strategies (walk / jump / sprint-jump with air turns)
                // already clear the pad-to-pad jumps; the exact input search is
                // far too expensive to run inside a tick loop.
                exact_jump_fallback: false,
                node_budget: 200_000,
                max_fall: 4,
                time_budget: Some(std::time::Duration::from_millis(60)),
                ..NavOptions::default()
            },
            ..PilotConfig::default()
        };
        self.begin_navigation(goal, config)
    }

    /// Arm one exact-destination leg.
    fn begin_navigation(&mut self, goal: Node, config: PilotConfig) -> Result<(), AgentError> {
        self.begin_navigation_with_candidates(goal, None, config)
    }

    /// Arm one leg whose destination can be any legal standing cell in a region.
    fn begin_navigation_to_any(
        &mut self,
        goals: Vec<Node>,
        config: PilotConfig,
    ) -> Result<(), AgentError> {
        let Some(first) = goals.first().copied() else {
            return Err(AgentError::MiningApproachUnavailable(
                "no standable position is within mining reach".to_owned(),
            ));
        };
        self.begin_navigation_with_candidates(first, Some(goals), config)
    }

    fn begin_navigation_with_candidates(
        &mut self,
        goal: Node,
        candidates: Option<Vec<Node>>,
        config: PilotConfig,
    ) -> Result<(), AgentError> {
        // A persistent A* frontier now advances a fixed batch per client tick.
        // Keep a finite budget only for synchronous preview helpers that reuse
        // these options; Pilot itself never restarts a timed-out full search.
        let config = PilotConfig {
            nav: NavOptions {
                time_budget: config
                    .nav
                    .time_budget
                    .or(Some(std::time::Duration::from_millis(250))),
                ..config.nav
            },
            ..config
        };
        if self.mining.is_some() || self.pending_mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            return Err(AgentError::FlyingUnsupported);
        }

        // A navigation leg owns movement; an armed crafting plan would fight it
        // for the cursor, so it is dropped instead of resumed later.
        self.crafting = None;
        let mut pilot = Pilot::new(config);
        if let Some(candidates) = candidates {
            if !pilot.set_goal_candidates(candidates) {
                return Err(AgentError::MiningApproachUnavailable(
                    "candidate set was empty".to_owned(),
                ));
            }
        } else {
            pilot.set_goal(goal);
        }
        self.navigation = Some(NavigationTask {
            pilot,
            goal,
            route: std::collections::VecDeque::new(),
            final_goal: None,
            leg_blocks: DEFAULT_COURSE_LEG,
            course_stall: 0,
        });
        self.navigation_ticks = 0;
        Ok(())
    }

    /// Start an auto-run route: a whole list of waypoints handed over once.
    ///
    /// The bot consumes the list by itself, one leg per arrival, so the brain
    /// does not have to poll and issue a tool call per waypoint. This is what
    /// makes a parkour run actually fast: the caller supplies the course, the
    /// tick loop drives it at 20 tps.
    pub fn start_route(&mut self, waypoints: Vec<Node>) -> Result<(), AgentError> {
        if waypoints.is_empty() || waypoints.len() > MAX_ROUTE_WAYPOINTS {
            return Err(AgentError::InvalidRouteWaypoints {
                got: waypoints.len(),
                max: MAX_ROUTE_WAYPOINTS,
            });
        }
        let mut queue: std::collections::VecDeque<Node> = waypoints.into();
        let first = queue.pop_front().expect("checked non-empty");
        // Route legs are exact. The single-goal path snaps a goal up to two
        // blocks onto standable terrain, which is right when the brain points at
        // a rough spot but wrong for a course: snapping a jump target back onto
        // the pad the bot is already standing on would silently skip the jump.
        // A bad waypoint should fail loudly instead.
        let config = PilotConfig {
            goal_snap_radius: 0,
            ..PilotConfig::default()
        };
        self.begin_navigation(first, config)?;
        if let Some(task) = self.navigation.as_mut() {
            task.route = queue;
        }
        Ok(())
    }

    /// Walk to a destination without being told every step.
    ///
    /// Each arrival plans the next short leg toward `final_goal` on freshly
    /// streamed chunks, so a hundred-block walk is one tool call instead of
    /// dozens. This is not decision making: the caller names the destination and
    /// the tick loop only keeps walking toward it, stopping the moment no leg
    /// makes progress.
    pub fn start_course(&mut self, goal: Node, leg_blocks: Option<i32>) -> Result<(), AgentError> {
        let leg = leg_blocks.unwrap_or(DEFAULT_COURSE_LEG);
        if !(1..=8).contains(&leg) {
            return Err(AgentError::InvalidCourseLeg(leg));
        }
        // The destination is a place, not a jump target, so a rough coordinate is
        // fine: snap it once onto a real standing cell up front. Failing here is
        // much better than walking a hundred blocks and then refusing to finish.
        let requested = goal;
        let Some(goal) = self.snap_course_goal(requested, 2) else {
            return Err(AgentError::CourseGoalNotStanding {
                x: requested.x,
                y: requested.y,
                z: requested.z,
                radius: 2,
            });
        };
        // Exact legs: a course leg that silently snapped backwards would make
        // the bot orbit its destination instead of reaching it.
        let config = PilotConfig {
            goal_snap_radius: 0,
            ..PilotConfig::default()
        };
        self.begin_navigation(goal, config)?;
        if let Some(task) = self.navigation.as_mut() {
            task.final_goal = Some(goal);
            task.leg_blocks = leg;
        }
        Ok(())
    }

    /// Snap a course destination onto a real standing cell within `radius`.
    fn snap_course_goal(&self, goal: Node, radius: i32) -> Option<Node> {
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let mut navigator = Navigator::new(&view, &self.block_table);
        navigator.snap_to_standing(goal, radius)
    }

    /// Plan the next short leg toward `final_goal` from `from`.
    ///
    /// Returns the leg's far end, or `None` when the destination is already
    /// reached. A leg is retried shorter before the course is declared stuck: a
    /// six-block plan can fail on a wall the bot could walk around in two-block
    /// steps, and giving up there would strand a route that is still walkable.
    fn plan_course_leg(
        &self,
        from: Node,
        final_goal: Node,
        leg_blocks: i32,
    ) -> Result<Option<Node>, LegError> {
        if from == final_goal {
            return Ok(None);
        }
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let mut attempt = leg_blocks;
        loop {
            match self.try_course_leg(&view, from, final_goal, attempt) {
                Ok(Some(next)) => return Ok(Some(next)),
                Ok(None) => return Ok(None),
                // Running out of wall clock says nothing about reachability, so
                // it must never be turned into "the course is blocked". Report
                // it as a retry and let the tick loop plan again.
                Err(LegError::OutOfTime) => return Err(LegError::OutOfTime),
                // Below two blocks there is nothing left to try: report the
                // smallest leg's reason, which is the most informative one.
                Err(reason) if attempt <= 2 => return Err(reason),
                Err(_) => {}
            }
            attempt = (attempt / 2).max(2);
        }
    }

    /// One attempt at a course leg of at most `leg_blocks` blocks.
    fn try_course_leg<V: BlockView + ?Sized>(
        &self,
        view: &V,
        from: Node,
        final_goal: Node,
        leg_blocks: i32,
    ) -> Result<Option<Node>, LegError> {
        // A leg is a step, not the whole journey: keep the node budget small so
        // one bad leg cannot stall the tick loop for seconds.
        let base = NavOptions::default();
        let options = NavOptions {
            node_budget: base.node_budget.min(6_000),
            // A course leg runs inside the tick loop. On a phone 6 000
            // expansions of real physics is seconds, and every one of those
            // seconds is a second the client is not ticking. Cap the wall clock
            // so a leg that cannot be planned cheaply reports `TimedOut` and the
            // caller retries with a shorter leg instead of freezing the bot.
            time_budget: Some(std::time::Duration::from_millis(120)),
            ..base
        };
        let mut navigator = Navigator::with_options(view, &self.block_table, options);

        let dx = final_goal.x - from.x;
        let dz = final_goal.z - from.z;
        let span = dx.abs().max(dz.abs());
        let leg_goal = if span <= leg_blocks {
            final_goal
        } else {
            // Aim short along the true direction, at the destination's height
            // first and at the current height as a fallback: a distant goal can
            // sit on a cliff top where a short aim has no standing cell at all.
            let scale = f64::from(leg_blocks) / f64::from(span);
            let aim_x = from.x + (f64::from(dx) * scale).round() as i32;
            let aim_z = from.z + (f64::from(dz) * scale).round() as i32;
            let at_goal_height = Node::new(aim_x, final_goal.y, aim_z);
            let at_own_height = Node::new(aim_x, from.y, aim_z);
            navigator
                .snap_to_standing(at_goal_height, 3)
                .or_else(|| navigator.snap_to_standing(at_own_height, 3))
                .ok_or_else(|| {
                    LegError::Unreachable(format!("no standable cell near aim ({aim_x},{aim_z})"))
                })?
        };
        match navigator.find_path(from, leg_goal) {
            Ok(path) => Ok(path.nodes.last().copied().filter(|node| *node != from)),
            // A wall-clock timeout is not a statement about the terrain. Keep it
            // separate so the retry loop can shorten the leg or wait instead of
            // declaring the whole course impassable.
            Err(PathError::TimedOut { .. }) => Err(LegError::OutOfTime),
            Err(error) => Err(LegError::Unreachable(format!(
                "course leg to {leg_goal:?} failed: {error}"
            ))),
        }
    }

    /// Cancel the active route without sending an additional movement input.
    pub fn cancel_navigation(&mut self) -> bool {
        let navigation = self.navigation.take().is_some();
        let pending_mining = self.pending_mining.take().is_some();
        navigation || pending_mining
    }

    /// Advance one navigation tick and send at most one vanilla movement sample.
    ///
    /// Physics is evaluated against the same live world view used by the Pilot.
    /// The sample updates ClientRuntime's local kinematics and packet tracker;
    /// later server corrections are consumed by next_update.
    pub async fn tick_navigation(&mut self) -> Result<Value, AgentError> {
        if self.navigation.is_none() {
            return if self.pending_mining.is_some() {
                self.finish_pending_mining().await
            } else {
                Ok(json!({ "status": "idle" }))
            };
        }
        if !self.runtime.has_authoritative_position() {
            self.navigation = None;
            return Err(AgentError::PlayerPositionUnavailable);
        }

        let kinematics = self.runtime.kinematics();
        let current = kinematics.movement;
        let position = [current.x, current.y, current.z];
        if !current.is_camera {
            self.navigation = None;
            return Err(AgentError::NotCameraPlayer);
        }
        if current.has_vehicle {
            self.navigation = None;
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            self.navigation = None;
            return Err(AgentError::FlyingUnsupported);
        }

        let velocity = [
            current.velocity_x,
            kinematics.velocity_y,
            current.velocity_z,
        ];
        let (step, settling) = {
            let task = self.navigation.as_mut().expect("checked above");
            let source = ClientWorldSource::new(self.runtime.state().world());
            let view = SourceView::new(&source);
            let step = task.pilot.step_with_velocity(
                &view,
                &self.block_table,
                position,
                velocity,
                current.on_ground,
            );
            (step, task.pilot.needs_settling_tick())
        };
        // Multi-goal A* resolves its true terminal cell only after popping the
        // minimum tick-cost goal. Keep diagnostics and tool results aligned with
        // that selected cell, not the first candidate in the input vector.
        if let Some(task) = self.navigation.as_mut()
            && let Some(resolved) = task.pilot.resolved_goal()
        {
            task.goal = resolved;
        }

        match step {
            PilotStep::Move(move_tick) => {
                // Executor already simulated this exact tick, including edge
                // hand-off rules such as starting a named jump from horizontal
                // rest. Re-simulating from the unsanitized runtime velocity here
                // made the packet state diverge from the trajectory Pilot checked.
                let next_position = move_tick.position;
                let next_velocity = move_tick.velocity;
                if !next_position.iter().all(|value| value.is_finite())
                    || !next_velocity.iter().all(|value| value.is_finite())
                {
                    self.navigation = None;
                    return Err(AgentError::InvalidPhysicsState);
                }

                let sample = MovementSample {
                    x: next_position[0],
                    y: next_position[1],
                    z: next_position[2],
                    yaw: move_tick.input.yaw as f32,
                    pitch: current.pitch,
                    on_ground: move_tick.on_ground,
                    velocity_x: next_velocity[0],
                    velocity_z: next_velocity[2],
                    sprinting: move_tick.input.sprint,
                    sneaking: move_tick.input.sneak,
                    is_camera: current.is_camera,
                    has_vehicle: current.has_vehicle,
                };
                self.runtime
                    .update_movement_with_vertical_velocity(sample, next_velocity[1])
                    .await?;
                self.navigation_ticks = self.navigation_ticks.saturating_add(1);
                let goal = self.navigation.as_ref().map(|task| node_json(task.goal));
                Ok(json!({
                    "status": "moving",
                    "goal": goal,
                    "position": next_position,
                    "tick": self.navigation_ticks
                }))
            }
            PilotStep::EdgeDone => {
                let goal = self.navigation.as_ref().map(|task| node_json(task.goal));
                Ok(json!({
                    "status": "edge_done",
                    "goal": goal,
                    "tick": self.navigation_ticks
                }))
            }
            // The player is inside its goal cell but still airborne. Unlike
            // ordinary planning retries, this state must emit a neutral packet:
            // Vanilla's client-authoritative player position only advances when
            // a movement sample is submitted, so waiting silently would deadlock
            // forever before the landing confirmation.
            PilotStep::Retrying if settling => {
                let input = TickInput {
                    sneak: current.sneaking,
                    ..TickInput::default()
                };
                let simulated = {
                    let source = ClientWorldSource::new(self.runtime.state().world());
                    let view = SourceView::new(&source);
                    Physics::new(&view, &self.block_table).tick(position, velocity, input)
                };
                if !simulated.position.iter().all(|value| value.is_finite())
                    || !simulated.velocity.iter().all(|value| value.is_finite())
                {
                    self.navigation = None;
                    return Err(AgentError::InvalidPhysicsState);
                }

                let sample = MovementSample {
                    x: simulated.position[0],
                    y: simulated.position[1],
                    z: simulated.position[2],
                    // Settling changes only the player position. Preserve the
                    // camera's yaw/pitch rather than snapping the view to zero.
                    yaw: current.yaw,
                    pitch: current.pitch,
                    on_ground: simulated.on_ground,
                    velocity_x: simulated.velocity[0],
                    velocity_z: simulated.velocity[2],
                    sprinting: false,
                    sneaking: current.sneaking,
                    is_camera: current.is_camera,
                    has_vehicle: current.has_vehicle,
                };
                self.runtime
                    .update_movement_with_vertical_velocity(sample, simulated.velocity[1])
                    .await?;
                self.navigation_ticks = self.navigation_ticks.saturating_add(1);
                let goal = self.navigation.as_ref().map(|task| node_json(task.goal));
                Ok(json!({
                    "status": "settling",
                    "goal": goal,
                    "position": simulated.position,
                    "on_ground": simulated.on_ground,
                    "tick": self.navigation_ticks
                }))
            }
            // The planner's bounded A* slice yielded. Nothing is sent; its open
            // frontier stays on Pilot and the next client tick resumes it.
            PilotStep::Retrying => Ok(json!({
                "status": "planning",
                "goal": self.navigation.as_ref().map(|task| node_json(task.pilot.goal().unwrap_or(task.goal))),
                "expanded": self.navigation.as_ref().and_then(|task| task.pilot.planning_expanded()),
                "tick": self.navigation_ticks
            })),
            PilotStep::Arrived(at) => {
                // A route drives itself: the next leg is armed on the very tick
                // the previous one lands, so the brain hands over a whole course
                // once instead of paying a tool round trip per waypoint. This is
                // the difference between a 20 tps parkour run and a crawl.
                let next = self.navigation.as_mut().and_then(|task| {
                    let next = task.route.pop_front()?;
                    task.goal = next;
                    task.pilot.set_goal(next);
                    Some((next, task.route.len()))
                });
                if let Some((next, remaining)) = next {
                    return Ok(json!({
                        "status": "waypoint",
                        "at": node_json(at),
                        "next": node_json(next),
                        "remaining": remaining,
                        "tick": self.navigation_ticks
                    }));
                }

                // No explicit leg left: if this is an auto-advancing course,
                // arm the next short leg toward the destination. Same reason as
                // the route: the tick loop drives, the brain does not babysit.
                let course = self
                    .navigation
                    .as_ref()
                    .and_then(|task| task.final_goal.map(|goal| (goal, task.leg_blocks)));
                if let Some((final_goal, leg)) = course {
                    match self.plan_course_leg(at, final_goal, leg) {
                        Ok(Some(next)) if next != at => {
                            let before = horizontal_distance(at, final_goal);
                            let after = horizontal_distance(next, final_goal);
                            // A detour may briefly add distance; only a run of
                            // legs that never closes in counts as an orbit.
                            let stalled = after >= before - 0.5;
                            let stall = self
                                .navigation
                                .as_mut()
                                .map(|task| {
                                    task.course_stall = if stalled {
                                        task.course_stall.saturating_add(1)
                                    } else {
                                        0
                                    };
                                    task.goal = next;
                                    task.pilot.set_goal(next);
                                    task.course_stall
                                })
                                .unwrap_or(0);
                            // Three sideways legs in a row is an orbit, not a
                            // detour. Stop and report instead of circling.
                            if stall >= MAX_COURSE_STALL_LEGS {
                                self.navigation = None;
                                return Ok(json!({
                                    "status": "failed",
                                    "at": node_json(at),
                                    "final_goal": node_json(final_goal),
                                    "error": "course stopped making progress toward the goal"
                                }));
                            }
                            return Ok(json!({
                                "status": "waypoint",
                                "at": node_json(at),
                                "next": node_json(next),
                                "final_goal": node_json(final_goal),
                                "tick": self.navigation_ticks
                            }));
                        }
                        Ok(_) => {
                            let stats = self
                                .navigation
                                .as_ref()
                                .map(|task| task.pilot.stats())
                                .unwrap_or_default();
                            self.navigation = None;
                            return Ok(json!({
                                "status": "arrived",
                                "at": node_json(at),
                                "final_goal": node_json(final_goal),
                                "plans": stats.plans,
                                "replans": stats.replans,
                                "edges": stats.edges,
                                "ticks": stats.ticks
                            }));
                        }
                        // Out of wall clock on this leg. The course is still
                        // open: keep the task and let the next tick try again.
                        // Tearing navigation down here would report a live
                        // course as blocked purely because a plan was slow.
                        Err(LegError::OutOfTime) => {
                            return Ok(json!({
                                "status": "planning",
                                "at": node_json(at),
                                "final_goal": node_json(final_goal),
                                "tick": self.navigation_ticks
                            }));
                        }
                        Err(LegError::Unreachable(reason)) => {
                            self.navigation = None;
                            return Ok(json!({
                                "status": "failed",
                                "at": node_json(at),
                                "final_goal": node_json(final_goal),
                                "error": reason
                            }));
                        }
                    }
                }

                if self.pending_mining.is_some() {
                    self.navigation = None;
                    return self.finish_pending_mining().await;
                }
                let stats = self
                    .navigation
                    .as_ref()
                    .map(|task| task.pilot.stats())
                    .unwrap_or_default();
                self.navigation = None;
                Ok(json!({
                    "status": "arrived",
                    "at": node_json(at),
                    "plans": stats.plans,
                    "replans": stats.replans,
                    "edges": stats.edges,
                    "ticks": stats.ticks
                }))
            }
            PilotStep::Failed => {
                let (error, goal, remaining) = match self.navigation.as_ref() {
                    Some(task) => (
                        task.pilot
                            .error()
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "navigation failed without a diagnostic".to_owned()),
                        Some(node_json(task.goal)),
                        task.route.len(),
                    ),
                    None => ("navigation failed without a diagnostic".to_owned(), None, 0),
                };
                self.navigation = None;
                if let Some(pending) = self.pending_mining.take() {
                    return Ok(json!({
                        "status": "approach_failed",
                        "target": block_pos_json(pending.position),
                        "error": error,
                        "goal": goal,
                        "remaining": remaining
                    }));
                }
                Ok(json!({
                    "status": "failed",
                    "error": error,
                    "goal": goal,
                    "remaining": remaining
                }))
            }
        }
    }

    /// Read nearby terrain without issuing movement or world-interaction packets.
    ///
    /// The returned grid uses the same vanilla collision-shape table as navigation:
    /// slabs report their true surface height, pits report their actual drop, and
    /// unloaded columns remain Unknown instead of being guessed as air.
    pub fn survey_terrain(&self, radius: i32) -> Result<Value, AgentError> {
        if !(0..=8).contains(&radius) {
            return Err(AgentError::InvalidSurveyRadius(radius));
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }

        let movement = self.runtime.kinematics().movement;
        let position = [movement.x, movement.y, movement.z];
        let centre = [
            floor_to_i32(movement.x)?,
            floor_to_i32(movement.y)?,
            floor_to_i32(movement.z)?,
        ];
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let columns = mcagent_nav::survey(&view, &self.block_table, position, radius);
        let holes = mcagent_nav::pits(&columns);

        let mut counts = [0_usize; 6];
        for column in &columns {
            counts[column_kind_index(column.kind)] += 1;
        }
        let mut serialized = Vec::with_capacity(columns.len());
        for column in &columns {
            serialized.push(terrain_column_json(*column));
        }
        let mut serialized_pits = Vec::with_capacity(holes.len());
        for column in &holes {
            serialized_pits.push(terrain_column_json(*column));
        }

        Ok(json!({
            "status": "observed",
            "radius": radius,
            "centre": {
                "x": centre[0],
                "feet_y": centre[1],
                "z": centre[2]
            },
            "column_count": columns.len(),
            "counts": {
                "unknown": counts[0],
                "air": counts[1],
                "solid": counts[2],
                "water": counts[3],
                "lava": counts[4],
                "hazard": counts[5]
            },
            "climbable_columns": columns.iter().filter(|column| column.climbable).count(),
            "pits_deepest_first": serialized_pits,
            "columns": serialized
        }))
    }

    /// Find named Vanilla blocks in a bounded volume around the player.
    /// Results are exact block-state matches, nearest-first, and read-only.
    pub fn find_blocks(&self, arguments: &Value) -> Result<Value, AgentError> {
        let query = parse_block_search_query(arguments)?;
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }

        let movement = self.runtime.kinematics().movement;
        let position = [movement.x, movement.y, movement.z];
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        scan_named_blocks(&view, position, &query)
    }

    /// Turn the local player's view toward the centre of a loaded block.
    ///
    /// The eye anchor uses the current synchronized Vanilla player pose. This
    /// changes only yaw/pitch; it does not raycast an outline shape or claim a
    /// line-of-sight hit, face, or interaction acknowledgement.
    pub async fn look_at_block(&mut self, block: BlockPos) -> Result<Value, AgentError> {
        // This helper is also used by finish_pending_mining after navigation
        // has arrived. A pending mining intent is not an independent conflict:
        // it is the reason the look update is being issued.
        if self.navigation.is_some() || self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }

        let mut sample = self.runtime.kinematics().movement;
        if !sample.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if sample.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }

        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let state = view
            .block_state(block.x, block.y, block.z)
            .ok_or(AgentError::LookTargetUnavailable)?;
        // In the pinned Vanilla 1.21.1 block-state catalogue, air is state 0.
        if state == 0 {
            return Err(AgentError::LookTargetIsAir);
        }

        // Entity tracked-data index 6 is POSE. A newly constructed Player starts
        // in STANDING (0); subsequent pose changes arrive through entity metadata.
        let pose_id = self
            .runtime
            .state()
            .player()
            .entity_metadata()
            .get(&6)
            .map(|value| value.as_i64().ok_or(AgentError::InvalidPlayerPoseMetadata))
            .transpose()?
            .unwrap_or(0);
        let eye_height =
            player_eye_height(pose_id).ok_or(AgentError::UnsupportedPlayerPose(pose_id))?;
        let eye = [sample.x, sample.y + eye_height, sample.z];
        let target = [
            f64::from(block.x) + 0.5,
            f64::from(block.y) + 0.5,
            f64::from(block.z) + 0.5,
        ];
        let (yaw, pitch, distance) = vanilla_look_angles(eye, target, sample.yaw)?;
        sample.yaw = yaw;
        sample.pitch = pitch;

        let update = self.runtime.update_movement(sample).await?;
        Ok(json!({
            "status": if update.movement.is_some() { "sent" } else { "already_aligned" },
            "target_block": { "x": block.x, "y": block.y, "z": block.z },
            "target_point": target,
            "eye_position": eye,
            "pose_id": pose_id,
            "yaw": yaw,
            "pitch": pitch,
            "distance": distance,
            "movement_packet": update.movement.map(|packet| packet.packet_name()),
            "server_accepted": Value::Null
        }))
    }

    /// Set the local player's Vanilla sprint/sneak action state without moving.
    ///
    /// This is mutually exclusive with navigation and mining because those
    /// tick-driven controllers own the movement flags while active. The
    /// MovementTracker emits only changed entity-action edges; a successful
    /// return confirms packet writes, not server acceptance.
    pub async fn set_player_movement_state(
        &mut self,
        sprinting: bool,
        sneaking: bool,
    ) -> Result<Value, AgentError> {
        if self.navigation.is_some() || self.mining.is_some() || self.pending_mining.is_some() {
            return Err(AgentError::MovementStateConflictsWithActiveTask);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }

        let mut sample = self.runtime.kinematics().movement;
        if !sample.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if sample.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }

        if sample.sprinting == sprinting && sample.sneaking == sneaking {
            return Ok(json!({
                "status": "unchanged",
                "sprinting": sprinting,
                "sneaking": sneaking,
                "commands": [],
                "movement_packet": Value::Null,
                "movement_state_source": "client_movement_tracker",
                "server_confirmed": Value::Null
            }));
        }

        sample.sprinting = sprinting;
        sample.sneaking = sneaking;
        let update = self.runtime.update_movement(sample).await?;
        let commands = update
            .commands
            .iter()
            .map(|command| command.wire_name())
            .collect::<Vec<_>>();
        Ok(json!({
            "status": if commands.is_empty() { "unchanged" } else { "sent" },
            "sprinting": sprinting,
            "sneaking": sneaking,
            "commands": commands,
            "movement_packet": update.movement.map(|packet| packet.packet_name()),
            "movement_state_source": "client_movement_tracker",
            "server_confirmed": Value::Null
        }))
    }

    /// Raycast the player's current view through Vanilla 1.21.1 block outlines.
    ///
    /// This is observational only. It uses the synchronized player pose, both
    /// hands' authoritative item IDs, and the current game mode's vanilla
    /// block-interaction reach. Fluid shapes are excluded. States
    /// whose outlines depend on unsupported world/context data fail closed.
    pub fn raycast_target(&self) -> Result<Value, AgentError> {
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }

        let pose_id = self
            .runtime
            .state()
            .player()
            .entity_metadata()
            .get(&6)
            .map(|value| value.as_i64().ok_or(AgentError::InvalidPlayerPoseMetadata))
            .transpose()?
            .unwrap_or(0);
        let eye_height =
            player_eye_height(pose_id).ok_or(AgentError::UnsupportedPlayerPose(pose_id))?;
        let eye = [movement.x, movement.y + eye_height, movement.z];
        let direction = vanilla_rotation_vector(movement.yaw, movement.pitch)?;
        let game_mode = self
            .runtime
            .state()
            .player()
            .game_mode()
            .ok_or(AgentError::GameModeUnavailable)?;
        let reach = block_interaction_reach(game_mode)?;
        let end = [
            eye[0] + direction[0] * reach,
            eye[1] + direction[1] * reach,
            eye[2] + direction[2] * reach,
        ];

        let inventory = self.runtime.state().inventory();
        if !inventory.player_inventory_synced() {
            return Err(AgentError::RaycastInventoryUnavailable(
                "window 0 has not received a complete authoritative snapshot".into(),
            ));
        }
        let selected_slot = self
            .runtime
            .state()
            .player()
            .selected_hotbar_slot()
            .ok_or_else(|| {
                AgentError::RaycastInventoryUnavailable(
                    "the server-selected hotbar slot is unknown".into(),
                )
            })?;
        let main_stack = inventory.hotbar_slot(selected_slot).ok_or_else(|| {
            AgentError::RaycastInventoryUnavailable(format!(
                "selected hotbar slot {selected_slot} is absent from the player inventory"
            ))
        })?;
        let off_stack = inventory.offhand().ok_or_else(|| {
            AgentError::RaycastInventoryUnavailable(
                "the offhand slot is absent from the player inventory".into(),
            )
        })?;
        let registries = self.runtime.state().world().registries();
        let options = RaycastOptions {
            main_hand_item_id: vanilla_outline_held_item_id(main_stack, registries)?,
            off_hand_item_id: vanilla_outline_held_item_id(off_stack, registries)?,
            ..RaycastOptions::default()
        };

        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let hit = builtin_outline_table()?
            .raycast(&view, eye, end, options)
            .map_err(|error| AgentError::BlockRaycast(error.to_string()))?;

        let context = json!({
            "eye_position": eye,
            "direction": direction,
            "yaw": movement.yaw,
            "pitch": movement.pitch,
            "pose_id": pose_id,
            "reach": reach,
            "main_hand_item_id": options.main_hand_item_id,
            "off_hand_item_id": options.off_hand_item_id,
            "fluid_handling": "none",
            "server_accepted": Value::Null
        });
        match hit {
            Some(hit) => Ok(json!({
                "status": "hit",
                "block": {
                    "x": hit.block.0,
                    "y": hit.block.1,
                    "z": hit.block.2
                },
                "state_id": hit.state_id,
                "point": hit.point,
                "face": ray_face_name(hit.face),
                "distance": hit.distance,
                "inside_block": hit.inside_block,
                "context": context
            })),
            None => Ok(json!({
                "status": "miss",
                "context": context
            })),
        }
    }

    /// Current player and task summary. Missing values remain JSON null rather
    /// than being presented as valid zeroes before their source has arrived.
    pub fn observe(&self) -> Value {
        let kinematics = self.runtime.kinematics();
        let movement = kinematics.movement;
        let ready = self.runtime.has_authoritative_position();
        let position = if ready {
            json!([movement.x, movement.y, movement.z])
        } else {
            Value::Null
        };
        let velocity = if ready {
            json!([
                movement.velocity_x,
                kinematics.velocity_y,
                movement.velocity_z
            ])
        } else {
            Value::Null
        };
        let player = self.runtime.state().player();
        let navigation = self
            .navigation
            .as_ref()
            .map(|task| {
                let stats = task.pilot.stats();
                json!({
                    "status": "running",
                    "goal": node_json(task.goal),
                    "final_goal": task.final_goal.map(node_json),
                    "route_remaining": task.route.len(),
                    "plans": stats.plans,
                    "replans": stats.replans,
                    "edges": stats.edges,
                    "ticks": stats.ticks
                })
            })
            .unwrap_or_else(|| json!({ "status": "idle" }));
        let mining = self
            .mining
            .map(|task| {
                json!({
                    "status": "running",
                    "position": block_pos_json(task.position),
                    "face": face_name(task.face),
                    "progress": task.progress
                })
            })
            .unwrap_or_else(|| json!({ "status": "idle" }));
        let crafting = self
            .crafting
            .as_ref()
            .map(|task| {
                json!({
                    "status": "running",
                    "recipe": task.recipe_id.as_str(),
                    "result_item_id": task.result_item_id,
                    "crafts_target": task.crafts_target,
                    "clicks": task.clicks
                })
            })
            .unwrap_or_else(|| json!({ "status": "idle" }));

        json!({
            "protocol_version": self.runtime.protocol_version(),
            "position_ready": ready,
            "player": {
                "entity_id": player.entity_id(),
                "position": position,
                "velocity": velocity,
                "yaw": if ready { json!(movement.yaw) } else { Value::Null },
                "pitch": if ready { json!(movement.pitch) } else { Value::Null },
                "on_ground": if ready { json!(movement.on_ground) } else { Value::Null },
                "sprinting": if ready { json!(movement.sprinting) } else { Value::Null },
                "sneaking": if ready { json!(movement.sneaking) } else { Value::Null },
                "movement_state_source": "client_movement_tracker",
                "health": player.health(),
                "food": player.food(),
                "game_mode": player.game_mode().map(|mode| format!("{mode:?}")),
                "selected_hotbar_slot": player.selected_hotbar_slot(),
                "inventory_synced": self.runtime.state().inventory().player_inventory_synced()
            },
            "inventory": self.inventory_snapshot(),
            "navigation": navigation,
            "mining": mining,
            "crafting": crafting
        })
    }

    /// Observe nearby tracked entities from synchronized vanilla 1.21.1 Play
    /// packets. Read-only: sends no packets and makes no movement decision.
    ///
    /// Entity type names come from the synchronized registry, with the pinned
    /// Vanilla item-entity ID as fallback. Distances are horizontal block
    /// distances from the local player; bearings are world-axis directions
    /// (north = -Z, south = +Z, west = -X, east = +X, matching vanilla), so the
    /// calling brain gets an unambiguous 方位 without depending on view yaw.
    /// The local player is always excluded by its synchronized entity id.
    pub fn observe_entities(&self, radius: f64, hostiles_only: bool) -> Result<Value, AgentError> {
        if !radius.is_finite() || radius < 0.0 || radius > 128.0 {
            return Err(AgentError::InvalidNumberArgument("radius"));
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }

        let movement = self.runtime.kinematics().movement;
        let origin = [movement.x, movement.y, movement.z];
        let local_id = self.runtime.state().player().entity_id();
        let registries = self.runtime.state().world().registries();
        let store = self.runtime.state().entities().store();

        let mut rows: Vec<Value> = Vec::new();
        let mut total = 0_usize;
        for entity in store.iter() {
            if Some(entity.entity_id) == local_id {
                continue;
            }
            total += 1;
            let position = entity.transform.position;
            let dx = position[0] - origin[0];
            let dz = position[2] - origin[2];
            let dy = position[1] - origin[1];
            let distance = (dx * dx + dz * dz).sqrt();
            if distance > radius {
                continue;
            }

            let type_name = registries
                .registry_entry("minecraft:entity_type", entity.entity_type)
                .map(|entry| entry.key.as_str())
                .or_else(|| {
                    (entity.entity_type
                        == mcagent_core::entity_runtime::VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID)
                        .then_some("minecraft:item")
                });
            let hostile = type_name.is_some_and(is_hostile_entity_name);
            if hostiles_only && !hostile {
                continue;
            }

            rows.push(json!({
                "entity_id": entity.entity_id,
                "entity_type": entity.entity_type,
                "entity_name": type_name,
                "hostile": hostile,
                "distance": distance,
                "bearing": world_bearing(dx, dz),
                "delta_y": dy,
                "position": position,
                "velocity": entity.transform.velocity,
                "head_yaw": entity.transform.head_yaw,
                "on_ground": entity.transform.on_ground,
                "item_stack": entity.item_stack.as_ref().map(|stack| item_entity_stack_json(stack, registries))
            }));
        }

        rows.sort_by(|a, b| {
            a["distance"]
                .as_f64()
                .unwrap_or(f64::MAX)
                .partial_cmp(&b["distance"].as_f64().unwrap_or(f64::MAX))
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Ok(json!({
            "status": "observed",
            "radius": radius,
            "hostiles_only": hostiles_only,
            "origin": origin,
            "tracked_entities": total,
            "visible_count": rows.len(),
            "entities": rows
        }))
    }

    /// Send a normal right-click entity interaction to a currently tracked target.
    ///
    /// The host supplies an entity selected by its current camera-targeting
    /// layer. The shared preflight revalidates that the target is still tracked,
    /// is not the local player, and remains within synchronized Vanilla reach.
    pub async fn interact_entity(
        &mut self,
        entity_id: i32,
        hand: Hand,
    ) -> Result<Value, AgentError> {
        self.interact_entity_with(
            entity_id,
            hand,
            EntityInteraction::Interact { hand },
            "interact_entity",
            None,
        )
        .await
    }

    /// Send Vanilla's part-sensitive entity interaction form.
    ///
    /// relative_hit is the host raycast hit position minus the entity origin,
    /// in world-axis coordinates (not an absolute world position). Vanilla uses
    /// this form for entities whose interaction depends on the clicked body part,
    /// such as equipping an armor stand. Non-finite offsets are rejected.
    pub async fn interact_entity_at(
        &mut self,
        entity_id: i32,
        hand: Hand,
        relative_hit: [f32; 3],
    ) -> Result<Value, AgentError> {
        validate_entity_interaction_hit(relative_hit)?;
        self.interact_entity_with(
            entity_id,
            hand,
            EntityInteraction::InteractAt { hand, relative_hit },
            "interact_entity_at",
            Some(relative_hit),
        )
        .await
    }

    async fn interact_entity_with(
        &mut self,
        entity_id: i32,
        hand: Hand,
        interaction: EntityInteraction,
        action_name: &'static str,
        relative_hit: Option<[f32; 3]>,
    ) -> Result<Value, AgentError> {
        if self.navigation.is_some() || self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }

        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }

        match self
            .runtime
            .state()
            .player()
            .game_mode()
            .ok_or(AgentError::GameModeUnavailable)?
        {
            GameMode::Survival | GameMode::Creative | GameMode::Adventure => {}
            GameMode::Spectator | GameMode::Unknown => {
                return Err(AgentError::UnsupportedEntityInteractionGameMode);
            }
        }

        let local_entity_id = self.runtime.state().player().entity_id();
        if local_entity_id == Some(entity_id) {
            return Err(AgentError::EntityTargetIsSelf);
        }

        let target = self
            .runtime
            .state()
            .entities()
            .store()
            .get(entity_id)
            .ok_or(AgentError::EntityTargetUnavailable(entity_id))?;
        // The protocol supplies a numeric entity-type ID in spawn_entity.
        // Entity type is a built-in vanilla registry, not a prerequisite for
        // encoding use_entity; keep the raw ID and treat the registry key as
        // optional metadata rather than rejecting otherwise valid targets.
        let entity_type_id = target.entity_type;
        let entity_type = self
            .runtime
            .state()
            .world()
            .registries()
            .registry_entry("minecraft:entity_type", entity_type_id)
            .map(|entry| entry.key.clone());
        let target_position = target.transform.position;

        // Vanilla PlayerEntity.canInteractWithEntityIn checks the shortest
        // distance from the eye to the target AABB. The tracked entity origin
        // is inside that AABB, so distance to this point is conservative without
        // inventing dimensions for every entity type.
        let pose_id = self
            .runtime
            .state()
            .player()
            .entity_metadata()
            .get(&6)
            .map(|value| value.as_i64().ok_or(AgentError::InvalidPlayerPoseMetadata))
            .transpose()?
            .unwrap_or(0);
        let eye_height =
            player_eye_height(pose_id).ok_or(AgentError::UnsupportedPlayerPose(pose_id))?;
        let eye = [movement.x, movement.y + eye_height, movement.z];
        let distance = entity_interaction_origin_distance(eye, target_position)?;
        let reach = player_entity_interaction_range(self.runtime.state().player().attributes())?;
        if distance >= reach {
            return Err(AgentError::EntityInteractionOutOfReach { distance, reach });
        }

        self.runtime
            .interact_entity(entity_id, interaction, movement.sneaking)
            .await?;

        Ok(json!({
            "status": "sent",
            "action": action_name,
            "entity_id": entity_id,
            "entity_type": entity_type,
            "entity_type_id": entity_type_id,
            "hand": hand_name(hand),
            "relative_hit": relative_hit,
            "eye_position": eye,
            "entity_origin": target_position,
            "distance": distance,
            "reach": reach,
            "reach_preflight": "conservative_entity_origin",
            "line_of_sight_checked": false,
            "server_confirmed": Value::Null
        }))
    }

    /// Begin breaking the loaded block currently selected by the agent's
    /// visual/world targeting layer. The client checks game mode, loaded block
    /// state, eye-block fluid state, and vanilla interaction reach before
    /// delegating break-delta calculation and packet sequencing to ClientRuntime.
    pub async fn start_mining_block(
        &mut self,
        position: BlockPos,
        face: Face,
    ) -> Result<Value, AgentError> {
        if self.navigation.is_some() || self.pending_mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if self.mining.is_some_and(|task| task.position == position) {
            return Ok(json!({
                "status": "already_mining",
                "position": block_pos_json(position),
                "progress": self.mining.map(|task| task.progress).unwrap_or(0.0)
            }));
        }
        if self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        // Mining takes over the tick loop and the hand, so an armed crafting
        // plan is dropped rather than resumed from a stale window.
        self.crafting = None;
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        let mode = self.mining_mode()?;
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        let reach = mining_interaction_reach(mode);
        let distance = mining_target_distance(
            movement.x,
            movement.y,
            movement.z,
            movement.sneaking,
            position,
        )?;

        let world_position = WorldBlockPosition::new(position.x, position.y, position.z);
        let target_state = self
            .runtime
            .state()
            .world()
            .block_state(world_position)
            .map_err(|error| AgentError::WorldQuery(error.to_string()))?
            .ok_or(AgentError::MiningTargetUnavailable)?;
        if mcagent_core::player::mining::vanilla_block_is_air(target_state).is_none() {
            return Err(AgentError::MiningTargetUnavailable);
        }
        if mcagent_core::player::mining::vanilla_block_is_air(target_state) == Some(true) {
            return Err(AgentError::MiningTargetIsAir);
        }
        if self.block_table.info(target_state).hardness().is_none() {
            return Err(AgentError::MiningTargetUnbreakable);
        }

        if distance > reach {
            let goals = self.mining_approach_goals(position, reach)?;
            let candidate_count = goals.len();
            self.begin_navigation_to_any(goals, PilotConfig::default())?;
            self.pending_mining = Some(PendingMiningTask { position });
            return Ok(json!({
                "status": "approaching",
                "target": block_pos_json(position),
                "approach_goal": Value::Null,
                "approach_goal_candidates": candidate_count,
                "distance": distance,
                "reach": reach,
                "estimated_travel_ticks": Value::Null,
                "approach_goal_strategy": "incremental_multi_goal_astar",
                "follow_up": "keep calling tick() and next_update() until mining_started; the planner chooses the cheapest reachable standable position within reach"
            }));
        }

        let submerged = self.player_eye_is_submerged()?;
        let update = self
            .runtime
            .start_mining_block_vanilla(position, face, mode, submerged)
            .await?;
        if !update.completed {
            self.mining = Some(MiningTask {
                position,
                face,
                progress: update.progress.unwrap_or(0.0),
            });
        } else {
            self.mining = None;
        }
        Ok(json!({
            "status": if update.completed { "completed" } else { "started" },
            "position": block_pos_json(position),
            "face": face_name(face),
            "submerged": submerged,
            "update": mining_update_json(&update)
        }))
    }

    /// Enumerate safe standing positions from which the selected block is within
    /// Vanilla's interaction reach. A* later selects the cheapest reachable one.
    fn mining_approach_goals(&self, target: BlockPos, reach: f64) -> Result<Vec<Node>, AgentError> {
        let movement = self.runtime.kinematics().movement;
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        mining_approach_goals(&view, &self.block_table, movement.sneaking, target, reach)
    }

    /// Complete a queued mining action once navigation reaches a candidate
    /// position. This rechecks actual reach, aims at the target, then requires
    /// the Vanilla outline raycast to hit the exact requested block.
    async fn finish_pending_mining(&mut self) -> Result<Value, AgentError> {
        let Some(pending) = self.pending_mining else {
            return Ok(json!({ "status": "idle" }));
        };
        if !self.runtime.has_authoritative_position() {
            return Ok(json!({
                "status": "waiting_for_player_state",
                "target": block_pos_json(pending.position)
            }));
        }
        if self.runtime.state().world().world().is_none() {
            return Ok(json!({
                "status": "waiting_for_world",
                "target": block_pos_json(pending.position)
            }));
        }

        let movement = self.runtime.kinematics().movement;
        let mode = self.mining_mode()?;
        let reach = mining_interaction_reach(mode);
        let distance = mining_target_distance(
            movement.x,
            movement.y,
            movement.z,
            movement.sneaking,
            pending.position,
        )?;
        if distance > reach - 0.15 {
            // Position corrections may invalidate the original destination.
            // Recompute all safe candidates and resume from the new live state.
            let goals = self.mining_approach_goals(pending.position, reach)?;
            let candidate_count = goals.len();
            self.pending_mining = None;
            let result = self.begin_navigation_to_any(goals, PilotConfig::default());
            self.pending_mining = Some(pending);
            result?;
            return Ok(json!({
                "status": "approaching",
                "target": block_pos_json(pending.position),
                "approach_goal": Value::Null,
                "approach_goal_candidates": candidate_count,
                "distance": distance,
                "reach": reach,
                "estimated_travel_ticks": Value::Null,
                "approach_goal_strategy": "incremental_multi_goal_astar",
                "replanned_after_server_correction": true
            }));
        }

        let look = match self.look_at_block(pending.position).await {
            Ok(value) => value,
            Err(AgentError::LookTargetUnavailable) => {
                return Ok(json!({
                    "status": "waiting_for_target",
                    "target": block_pos_json(pending.position)
                }));
            }
            Err(AgentError::LookTargetIsAir) => {
                self.pending_mining = None;
                return Ok(json!({
                    "status": "target_changed",
                    "reason": "target_is_air",
                    "target": block_pos_json(pending.position)
                }));
            }
            Err(error) => return Err(error),
        };

        let hit = match self.raycast_target() {
            Ok(value) => value,
            Err(AgentError::RaycastInventoryUnavailable(_)) => {
                return Ok(json!({
                    "status": "waiting_for_inventory",
                    "target": block_pos_json(pending.position),
                    "look": look
                }));
            }
            Err(error) => return Err(error),
        };
        let matches_target = hit["status"] == "hit"
            && hit["block"]["x"].as_i64() == Some(i64::from(pending.position.x))
            && hit["block"]["y"].as_i64() == Some(i64::from(pending.position.y))
            && hit["block"]["z"].as_i64() == Some(i64::from(pending.position.z));
        if !matches_target {
            self.pending_mining = None;
            return Ok(json!({
                "status": "approach_failed",
                "reason": "target_not_in_line_of_sight",
                "target": block_pos_json(pending.position),
                "look": look,
                "raycast": hit
            }));
        }

        let face = parse_face(&hit["face"])?;
        self.pending_mining = None;
        let mining = self.start_mining_block(pending.position, face).await?;
        Ok(json!({
            "status": "mining_started",
            "target": block_pos_json(pending.position),
            "mining": mining,
            "look": look,
            "raycast": hit
        }))
    }

    /// Advance the active mining state machine by one client player tick.
    /// The host should call tick() at the client movement cadence, not ask the
    /// language model to issue a tool call twenty times per second.
    pub async fn tick_mining(&mut self) -> Result<Value, AgentError> {
        let Some(task) = self.mining else {
            return Ok(json!({ "status": "idle" }));
        };
        let movement = self.runtime.kinematics().movement;
        if !self.runtime.has_authoritative_position() {
            self.runtime.cancel_mining_block().await?;
            self.mining = None;
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if !movement.is_camera || movement.has_vehicle {
            let update = self.runtime.cancel_mining_block().await?;
            self.mining = None;
            return Ok(json!({
                "status": "cancelled",
                "reason": if movement.has_vehicle { "mounted" } else { "not_camera_player" },
                "update": mining_update_json(&update)
            }));
        }

        let mode = match self.mining_mode() {
            Ok(mode) => mode,
            Err(error) => {
                self.runtime.cancel_mining_block().await?;
                self.mining = None;
                return Err(error);
            }
        };
        let reach = mining_interaction_reach(mode);
        let distance = mining_target_distance(
            movement.x,
            movement.y,
            movement.z,
            movement.sneaking,
            task.position,
        )?;
        if distance > reach {
            let update = self.runtime.cancel_mining_block().await?;
            self.mining = None;
            return Ok(json!({
                "status": "cancelled",
                "reason": "target_out_of_reach",
                "distance": distance,
                "reach": reach,
                "update": mining_update_json(&update)
            }));
        }

        let target_position =
            WorldBlockPosition::new(task.position.x, task.position.y, task.position.z);
        let target_state = match self
            .runtime
            .state()
            .world()
            .block_state(target_position)
            .map_err(|error| AgentError::WorldQuery(error.to_string()))?
        {
            Some(state) => state,
            None => {
                let update = self.runtime.cancel_mining_block().await?;
                self.mining = None;
                return Ok(json!({
                    "status": "cancelled",
                    "reason": "target_chunk_unloaded",
                    "update": mining_update_json(&update)
                }));
            }
        };
        if mcagent_core::player::mining::vanilla_block_is_air(target_state) == Some(true) {
            let update = self.runtime.tick_mining_block_vanilla(false).await?;
            self.mining = None;
            return Ok(json!({
                "status": "target_changed",
                "reason": "server_block_is_air",
                "update": mining_update_json(&update)
            }));
        }

        let submerged = match self.player_eye_is_submerged() {
            Ok(submerged) => submerged,
            Err(error) => {
                let update = self.runtime.cancel_mining_block().await?;
                self.mining = None;
                return Ok(json!({
                    "status": "cancelled",
                    "reason": "eye_block_unavailable",
                    "error": error.to_string(),
                    "update": mining_update_json(&update)
                }));
            }
        };
        let update = self.runtime.tick_mining_block_vanilla(submerged).await?;
        if update.completed {
            self.mining = None;
        } else if let Some(progress) = update.progress
            && let Some(task) = self.mining.as_mut()
        {
            task.progress = progress;
        }
        Ok(json!({
            "status": if update.completed { "completed" } else { "mining" },
            "position": block_pos_json(task.position),
            "face": face_name(task.face),
            "progress": self.mining.map(|task| task.progress).or(update.progress),
            "update": mining_update_json(&update)
        }))
    }

    /// Cancel the active mining target using vanilla ABORT_DESTROY_BLOCK.
    pub async fn cancel_mining_block(&mut self) -> Result<Value, AgentError> {
        if let Some(pending) = self.pending_mining.take() {
            self.navigation = None;
            return Ok(json!({
                "status": "cancelled_before_mining",
                "target": block_pos_json(pending.position),
                "update": Value::Null
            }));
        }
        if self.mining.is_none() {
            return Ok(json!({ "status": "idle" }));
        }
        let update = self.runtime.cancel_mining_block().await?;
        self.mining = None;
        Ok(json!({
            "status": "cancelled",
            "update": mining_update_json(&update)
        }))
    }

    /// Place the selected main-hand block on the clicked face.
    ///
    /// The host camera-targeting layer supplies the clicked block, face and
    /// normalized hit cursor. This version resolves only simple single-state
    /// vanilla block items; stairs, slabs, doors, logs and other stateful blocks
    /// need a separate vanilla placement-state resolver.
    ///
    /// A sent result means the vanilla PlayerInteractBlock packet was written.
    /// The server's subsequent world update remains authoritative.
    pub async fn place_block(
        &mut self,
        clicked: BlockPos,
        face: Face,
        cursor: [f32; 3],
        inside_block: bool,
    ) -> Result<Value, AgentError> {
        if self.navigation.is_some() || self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        let mode = self.mining_mode()?;
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        let cursor = cursor.map(f64::from);
        validate_placement_hit(face, cursor)?;
        let distance = placement_hit_distance(
            movement.x,
            movement.y,
            movement.z,
            movement.sneaking,
            clicked,
            cursor,
        )?;
        let reach = mining_interaction_reach(mode);
        if distance > reach {
            return Err(AgentError::BlockInteractionOutOfReach { distance, reach });
        }

        let clicked_state = self
            .runtime
            .state()
            .world()
            .block_state(WorldBlockPosition::new(clicked.x, clicked.y, clicked.z))
            .map_err(|error| AgentError::WorldQuery(error.to_string()))?
            .ok_or(AgentError::PlacementClickedBlockUnavailable)?;
        match mcagent_core::player::mining::vanilla_block_is_air(clicked_state) {
            Some(false) => {}
            Some(true) => return Err(AgentError::PlacementClickedBlockIsAir),
            None => return Err(AgentError::PlacementClickedBlockUnavailable),
        }

        if !self.runtime.state().inventory().player_inventory_synced() {
            return Err(AgentError::PlacementInventoryUnavailable);
        }
        let selected_slot = self
            .runtime
            .state()
            .player()
            .selected_hotbar_slot()
            .ok_or(AgentError::PlacementInventoryUnavailable)?;
        let held_stack = self
            .runtime
            .state()
            .inventory()
            .hotbar_slot(selected_slot)
            .ok_or(AgentError::PlacementInventoryUnavailable)?;
        if held_stack.is_empty() {
            return Err(AgentError::PlacementHandEmpty);
        }
        let item_name = self
            .runtime
            .state()
            .world()
            .registries()
            .registry_entry("minecraft:item", held_stack.item_id)
            .map(|entry| entry.key.clone())
            .ok_or_else(|| {
                AgentError::UnsupportedPlacementItem(format!("item#{}", held_stack.item_id))
            })?;
        let item_path = item_name
            .strip_prefix("minecraft:")
            .ok_or_else(|| AgentError::UnsupportedPlacementItem(item_name.to_owned()))?;
        let placed_state = vanilla_single_state_block_state(item_path)
            .ok_or_else(|| AgentError::UnsupportedPlacementItem(item_name.to_owned()))?;

        let target = adjacent_block(clicked, face)?;
        let source = ClientWorldSource::new(self.runtime.state().world());
        let view = SourceView::new(&source);
        let placement = mcagent_nav::can_place(
            &view,
            &self.block_table,
            [movement.x, movement.y, movement.z],
            (target.x, target.y, target.z),
            placed_state,
        );
        if !placement.allowed {
            return Err(AgentError::PlacementRefused(
                placement
                    .refusal
                    .map(|reason| reason.to_string())
                    .unwrap_or_else(|| "unknown placement refusal".to_owned()),
            ));
        }

        self.runtime
            .interact_block(BlockUse {
                hand: Hand::Main,
                position: clicked,
                face,
                cursor: cursor.map(|value| value as f32),
                inside_block,
            })
            .await?;

        Ok(json!({
            "status": "sent",
            "clicked": block_pos_json(clicked),
            "face": face_name(face),
            "target": block_pos_json(target),
            "item": item_name,
            "placed_state_id_preflight": placed_state,
            "preflight": "allowed",
            "server_confirmed": Value::Null
        }))
    }

    /// Activate a loaded block using the same face-hit and reach checks as placement.
    ///
    /// This is the generic right-click path for buttons, levers, doors, containers,
    /// crafting stations and other block behaviors. The host camera-targeting layer
    /// must provide the actual hit point; the server remains authoritative for the
    /// block's interaction result and any Adventure-mode predicates.
    pub async fn interact_block(
        &mut self,
        clicked: BlockPos,
        face: Face,
        cursor: [f32; 3],
        inside_block: bool,
        hand: Hand,
    ) -> Result<Value, AgentError> {
        if self.navigation.is_some() || self.mining.is_some() {
            return Err(AgentError::ConflictingWorldTasks);
        }
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }

        let cursor = cursor.map(f64::from);
        validate_placement_hit(face, cursor)?;
        let distance = placement_hit_distance(
            movement.x,
            movement.y,
            movement.z,
            movement.sneaking,
            clicked,
            cursor,
        )?;
        let reach = block_interaction_reach(
            self.runtime
                .state()
                .player()
                .game_mode()
                .ok_or(AgentError::GameModeUnavailable)?,
        )?;
        if distance > reach {
            return Err(AgentError::PlacementOutOfReach { distance, reach });
        }

        let clicked_state = self
            .runtime
            .state()
            .world()
            .block_state(WorldBlockPosition::new(clicked.x, clicked.y, clicked.z))
            .map_err(|error| AgentError::WorldQuery(error.to_string()))?
            .ok_or(AgentError::PlacementClickedBlockUnavailable)?;
        match mcagent_core::player::mining::vanilla_block_is_air(clicked_state) {
            Some(false) => {}
            Some(true) => return Err(AgentError::PlacementClickedBlockIsAir),
            None => return Err(AgentError::PlacementClickedBlockUnavailable),
        }

        self.runtime
            .interact_block(BlockUse {
                hand,
                position: clicked,
                face,
                cursor: cursor.map(|value| value as f32),
                inside_block,
            })
            .await?;

        Ok(json!({
            "status": "sent",
            "action": "interact_block",
            "clicked": block_pos_json(clicked),
            "face": face_name(face),
            "hand": hand_name(hand),
            "server_confirmed": Value::Null
        }))
    }

    /// Use the selected item in one hand at the player's current rotation.
    /// Long-duration actions (bows, food, shields) can be released with the
    /// stop_using_item tool.
    pub async fn use_item(&mut self, hand: Hand) -> Result<Value, AgentError> {
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        let movement = self.runtime.kinematics().movement;
        if !movement.yaw.is_finite() || !movement.pitch.is_finite() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        self.runtime
            .use_item(ItemUse {
                hand,
                yaw: movement.yaw,
                pitch: movement.pitch,
            })
            .await?;
        Ok(json!({
            "status": "sent",
            "action": "use_item",
            "hand": hand_name(hand),
            "server_confirmed": Value::Null
        }))
    }

    /// Release a held item-use action (bow draw, eating, shield use, etc.).
    pub async fn stop_using_item(&mut self) -> Result<Value, AgentError> {
        self.runtime.stop_using_item().await?;
        Ok(json!({
            "status": "sent",
            "action": "stop_using_item",
            "server_confirmed": Value::Null
        }))
    }

    /// Swap the currently selected main-hand stack with the offhand.
    ///
    /// Requires a complete authoritative player-inventory snapshot so the
    /// before-state is known. The action uses Vanilla's SWAP_ITEM_WITH_OFFHAND
    /// packet; the following server slot updates, not this packet write, confirm
    /// the result.
    pub async fn swap_offhand(&mut self) -> Result<Value, AgentError> {
        match self
            .runtime
            .state()
            .player()
            .game_mode()
            .ok_or(AgentError::GameModeUnavailable)?
        {
            GameMode::Survival | GameMode::Creative | GameMode::Adventure => {}
            GameMode::Spectator | GameMode::Unknown => {
                return Err(AgentError::UnsupportedOffhandSwapGameMode);
            }
        }

        let inventory = self.runtime.state().inventory();
        if !inventory.player_inventory_synced() {
            return Err(AgentError::PlayerInventoryUnavailable);
        }
        let selected_slot = self
            .runtime
            .state()
            .player()
            .selected_hotbar_slot()
            .ok_or(AgentError::PlayerInventoryUnavailable)?;
        let main_hand = inventory
            .hotbar_slot(selected_slot)
            .ok_or(AgentError::PlayerInventoryUnavailable)?;
        let off_hand = inventory
            .offhand()
            .ok_or(AgentError::PlayerInventoryUnavailable)?;
        let registries = self.runtime.state().world().registries();
        let before_main_hand = item_stack_json(main_hand, registries);
        let before_off_hand = item_stack_json(off_hand, registries);

        self.runtime.swap_item_with_offhand().await?;

        Ok(json!({
            "status": "sent",
            "action": "swap_offhand",
            "selected_hotbar_slot": selected_slot,
            "last_known_client_hands": {
                "main_hand": before_main_hand,
                "off_hand": before_off_hand
            },
            "server_confirmed": Value::Null
        }))
    }

    /// Observe the active Crafter's server-synchronized grid configuration.
    ///
    /// Slot properties arrive independently, so each enabled flag is represented
    /// as true, false, or null (not yet synchronized). The triggered property is
    /// included only when the complete ten-property snapshot is available.
    pub fn crafter_status(&self) -> Result<Value, AgentError> {
        let properties = self.runtime.crafter_properties()?;
        let enabled_slots = (0_u8..9)
            .map(|slot| self.runtime.crafter_slot_enabled(slot))
            .collect::<Result<Vec<_>, _>>()?;
        let known_slots = enabled_slots.iter().filter(|state| state.is_some()).count();
        Ok(json!({
            "status": if properties.is_some() { "synchronized" } else if known_slots > 0 {
                "partially_synchronized"
            } else {
                "awaiting_properties"
            },
            "enabled_slots": enabled_slots,
            "known_slots": known_slots,
            "triggered": properties.as_ref().map(|value| value.triggered),
            "properties_complete": properties.is_some()
        }))
    }

    /// Enable or disable one empty Crafter input slot.
    ///
    /// The core runtime validates the active menu, synchronized slot property,
    /// slot bounds and empty-slot invariant. The server's following property
    /// packet remains the authoritative confirmation.
    pub async fn set_crafter_slot_enabled(
        &mut self,
        slot: u8,
        enabled: bool,
    ) -> Result<Value, AgentError> {
        if slot >= 9 {
            return Err(AgentError::InvalidCrafterSlot(i32::from(slot)));
        }
        let before = self
            .runtime
            .crafter_slot_enabled(slot)?
            .ok_or(AgentError::CrafterSlotStateUnavailable(slot))?;
        if before == enabled {
            return Ok(json!({
                "status": "unchanged",
                "slot": slot,
                "enabled": before,
                "server_confirmed": true
            }));
        }
        self.runtime.set_crafter_slot_enabled(slot, enabled).await?;
        Ok(json!({
            "status": "sent",
            "slot": slot,
            "before_enabled": before,
            "requested_enabled": enabled,
            "server_confirmed": Value::Null
        }))
    }

    /// Advance every active client-side task by one tick.
    pub async fn tick(&mut self) -> Result<Value, AgentError> {
        // Shulker animation advances at client game-tick cadence, independently
        // of network packet frequency and whether navigation/mining are active.
        self.runtime.state_mut().world_mut().tick_block_entities();
        let respawn_requested = self.maybe_request_respawn().await?;
        let navigation = self.tick_navigation().await?;
        let mining = self.tick_mining().await?;
        let mut crafting = self.tick_crafting().await?;
        match crafting.get("status").and_then(Value::as_str) {
            Some("done" | "failed") => self.last_crafting_status = Some(crafting.clone()),
            Some("idle") if self.crafting.is_none() => {
                if let Some(last) = self.last_crafting_status.as_ref() {
                    crafting = last.clone();
                }
            }
            _ => {}
        }
        Ok(json!({
            "respawn_requested": respawn_requested,
            "navigation": navigation,
            "mining": mining,
            "crafting": crafting
        }))
    }

    /// Ask the server to respawn once the synchronized health has read zero for
    /// the vanilla death-screen delay, mirroring the Python reference bot. A
    /// dead player cannot walk or mine, so any active task is dropped instead
    /// of being resumed from a stale pose. A retry re-arms the timer, so a
    /// server that ignores the request is asked again after another delay.
    async fn maybe_request_respawn(&mut self) -> Result<bool, AgentError> {
        let health = self.runtime.state().player().health();
        let dead = health.is_some_and(|health| health <= 0.0);
        if !dead {
            self.dead_since = None;
            return Ok(false);
        }
        self.navigation = None;
        self.pending_mining = None;
        self.mining = None;
        self.crafting = None;
        let now = std::time::Instant::now();
        if self.dead_since.is_none() {
            self.dead_since = Some(now);
            return Ok(false);
        }
        if !respawn_request_due(health, self.dead_since, now) {
            return Ok(false);
        }
        self.dead_since = Some(now);
        let payload = json!({ "actionId": "perform_respawn" });
        self.runtime.send_packet("client_command", &payload).await?;
        Ok(true)
    }

    /// Resolve one item name from the server-synchronized item registry,
    /// falling back to the pinned 1.21.1 vanilla catalogue for offline probes.
    fn crafting_item_id(&self, raw: &str) -> Option<i32> {
        let normalized = raw.trim().to_ascii_lowercase();
        let path = normalized.strip_prefix("minecraft:").unwrap_or(&normalized);
        if path.is_empty()
            || !path.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            })
        {
            return None;
        }
        let key = format!("minecraft:{path}");
        self.runtime
            .state()
            .world()
            .registries()
            .registry_id("minecraft:item", &key)
            .or_else(|| vanilla_item_id(path))
    }

    /// Resolve the active crafting surface: the always-present player 2x2 grid
    /// when no container is open, or an opened vanilla crafting table.
    fn crafting_window(&self) -> Option<u8> {
        let inventory = self.runtime.state().inventory();
        if let Some(window_id) = inventory.opened_window() {
            let window = inventory.window(window_id)?;
            return (window.inventory_type_key.as_deref() == Some("minecraft:crafting")
                && window.container.slots.len() == CRAFTING_MENU_SLOTS)
                .then_some(window_id);
        }
        (inventory.player_inventory_synced()
            && inventory.player_screen_slots().len() == CRAFTING_MENU_SLOTS)
            .then_some(0)
    }

    /// Count one item across the 36 visible player slots of an open crafting
    /// window (10..=36 main inventory, 37..=45 hotbar).
    fn crafting_window_item_count(&self, window_id: u8, item_id: i32) -> i32 {
        let inventory = self.runtime.state().inventory();
        let Some(slots) = crafting_window_slots(inventory, window_id) else {
            return 0;
        };
        let (start, end) = crafting_inventory_bounds(window_id);
        slots[start..end]
            .iter()
            .filter(|stack| stack.item_id == item_id)
            .map(|stack| stack.count)
            .sum()
    }

    /// Count one item across the visible player slots and crafting grid.
    fn crafting_window_available(&self, window_id: u8, item_id: i32) -> i32 {
        let inventory = self.runtime.state().inventory();
        let Some(slots) = crafting_window_slots(inventory, window_id) else {
            return 0;
        };
        let grid_end = if window_id == 0 { 5 } else { 10 };
        let (inventory_start, inventory_end) = crafting_inventory_bounds(window_id);
        slots[1..grid_end]
            .iter()
            .chain(slots[inventory_start..inventory_end].iter())
            .filter(|stack| stack.item_id == item_id)
            .map(|stack| stack.count)
            .sum()
    }

    /// Arm a high-level craft request against the player inventory grid or an
    /// open vanilla crafting table. The work is driven one click per client
    /// tick by `tick_crafting`, so the host can keep draining server updates
    /// between clicks and every click carries the current ScreenHandler state id.
    pub fn start_crafting(
        &mut self,
        item: &str,
        count: i64,
        recipe: Option<&str>,
    ) -> Result<Value, AgentError> {
        if !(1..=i64::from(MAX_CRAFTING_COUNT)).contains(&count) {
            return Err(AgentError::InvalidCraftingCount(MAX_CRAFTING_COUNT, count));
        }
        let count = count as u32;
        match self.runtime.state().player().game_mode() {
            Some(GameMode::Survival | GameMode::Creative | GameMode::Adventure) => {}
            Some(_) | None => return Err(AgentError::UnsupportedCraftingGameMode),
        }
        if self.crafting.is_some() {
            return Err(AgentError::CraftingTaskActive);
        }
        if self.navigation.is_some() || self.mining.is_some() || self.pending_mining.is_some() {
            return Err(AgentError::CraftingConflictsWithWorldTask);
        }
        let Some(window_id) = self.crafting_window() else {
            return Err(AgentError::CraftingWindowUnavailable);
        };
        if !self.runtime.state().recipes().recipes_received() {
            return Err(AgentError::CraftingKnowledgeUnavailable);
        }
        if !self.runtime.state().inventory().cursor().is_empty() {
            return Err(AgentError::CraftingCursorNotEmpty);
        }
        let item_id = self
            .crafting_item_id(item)
            .ok_or_else(|| AgentError::UnknownCraftingItem(item.to_owned()))?;

        let (selected_id, result_item_id, result_per_craft, placement) = {
            let recipes = self.runtime.state().recipes();
            let candidates: Vec<&CraftingRecipe> = recipes
                .crafting_recipes()
                .iter()
                .filter(|candidate| candidate.result().item_id == item_id)
                .collect();
            let selected = match recipe {
                Some(raw) => {
                    let normalized = raw.trim().to_ascii_lowercase();
                    let with_namespace = if normalized.starts_with("minecraft:") {
                        normalized.clone()
                    } else {
                        format!("minecraft:{normalized}")
                    };
                    candidates
                        .iter()
                        .copied()
                        .find(|candidate| {
                            candidate.id() == normalized || candidate.id() == with_namespace
                        })
                        .ok_or_else(|| AgentError::UnknownCraftingRecipe(raw.to_owned()))?
                }
                None => match candidates.as_slice() {
                    [] => return Err(AgentError::NoCraftingRecipeForItem(item.to_owned())),
                    [only] => *only,
                    many => {
                        let ids = many
                            .iter()
                            .map(|candidate| candidate.id())
                            .take(8)
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(AgentError::AmbiguousCraftingRecipe(ids));
                    }
                },
            };
            let result = selected.result().clone();
            let placement = selected.placement_grid();
            let placement = if window_id == 0 {
                player_crafting_placement(selected, placement).ok_or_else(|| {
                    AgentError::CraftingRecipeDoesNotFitPlayerGrid(selected.id().to_owned())
                })?
            } else {
                placement
            };
            (
                selected.id().to_owned(),
                result.item_id,
                result.count.max(1),
                placement,
            )
        };
        let crafts_target = count.div_ceil(result_per_craft as u32);

        // Choose one concrete item id per planned cell. A vanilla ingredient
        // may accept several items (any planks for sticks); prefer the one the
        // player actually holds most of.
        let mut cell_items: [Option<i32>; 9] = [None; 9];
        for (cell, ids) in placement.iter().enumerate() {
            if ids.is_empty() {
                continue;
            }
            let best = ids
                .iter()
                .copied()
                .max_by_key(|candidate| self.crafting_window_available(window_id, *candidate))
                .unwrap_or(ids[0]);
            cell_items[cell] = Some(best);
        }

        // Occupied grid cells outside the plan would make the result
        // unpredictable; refuse instead of clearing someone else's grid.
        {
            let inventory = self.runtime.state().inventory();
            let slots = crafting_window_slots(inventory, window_id)
                .ok_or(AgentError::CraftingWindowUnavailable)?;
            for (cell, planned) in cell_items.iter().enumerate() {
                let Some(slot) = crafting_grid_slot(window_id, cell) else {
                    if planned.is_some() {
                        return Err(AgentError::CraftingRecipeDoesNotFitPlayerGrid(
                            selected_id.clone(),
                        ));
                    }
                    continue;
                };
                let stack = &slots[slot];
                if !stack.is_empty() && planned != &Some(stack.item_id) {
                    return Err(AgentError::CraftingGridOccupied);
                }
            }
        }

        // Check the whole request against what is already visible. Remainder
        // ingredients are still consumed one per craft, so a plain count is
        // the honest pre-check here.
        let mut needed_per_craft: HashMap<i32, i32> = HashMap::new();
        for cell in cell_items.iter().flatten() {
            *needed_per_craft.entry(*cell).or_insert(0) += 1;
        }
        for (ingredient, per_craft) in &needed_per_craft {
            let available = self.crafting_window_available(window_id, *ingredient);
            let needed = i64::from(*per_craft) * i64::from(crafts_target);
            if i64::from(available) < needed {
                return Err(AgentError::CraftingIngredientsInsufficient(
                    selected_id.clone(),
                ));
            }
        }

        let baseline_inventory_count = self.crafting_window_item_count(window_id, result_item_id);
        self.last_crafting_status = None;
        self.crafting = Some(CraftingTask {
            recipe_id: selected_id.clone(),
            result_item_id,
            result_per_craft,
            crafts_target,
            baseline_inventory_count,
            window_id,
            cell_items,
            clicks: 0,
            last_click_at: None,
        });
        Ok(json!({
            "status": "accepted",
            "recipe": selected_id,
            "item_id": item_id,
            "result_per_craft": result_per_craft,
            "crafts_target": crafts_target,
            "window_id": window_id,
            "grid_size": if window_id == 0 { 2 } else { 3 },
            "grid_plan": placement,
            "follow_up": "keep calling tick() and next_update(); one click is sent per tick until done or failed"
        }))
    }

    /// Advance an armed craft request by at most one Click Container.
    ///
    /// The next click is derived from the live window every tick, so a server
    /// correction or a stale-state-id rejection is self-healing instead of
    /// replaying a stale script.
    async fn tick_crafting(&mut self) -> Result<Value, AgentError> {
        let Some(task) = self.crafting.clone() else {
            return Ok(json!({ "status": "idle" }));
        };
        let Some(window_id) = self.crafting_window() else {
            self.crafting = None;
            return Ok(json!({
                "status": "failed",
                "reason": "crafting_window_closed",
                "recipe": task.recipe_id.as_str()
            }));
        };
        if window_id != task.window_id {
            self.crafting = None;
            return Ok(json!({
                "status": "failed",
                "reason": "crafting_window_replaced",
                "recipe": task.recipe_id.as_str()
            }));
        }

        let crafted = self.crafting_window_item_count(window_id, task.result_item_id)
            - task.baseline_inventory_count;
        let crafts_done = (if crafted > 0 {
            crafted / task.result_per_craft
        } else {
            0
        }) as u32;
        if crafts_done >= task.crafts_target {
            return self.finish_crafting(task, crafted).await;
        }
        let remaining_crafts = task.crafts_target - crafts_done;

        // Wait for the previous click to reconcile so the next packet carries
        // the server's current ScreenHandler state id.
        if let Some(last) = task.last_click_at {
            let elapsed = last.elapsed();
            if elapsed < CRAFTING_CLICK_SETTLE {
                return Ok(json!({
                    "status": "settling",
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted
                }));
            }
            if !self.runtime.pending_inventory_action_ids().is_empty()
                && elapsed < CRAFTING_RECONCILE_WAIT
            {
                return Ok(json!({
                    "status": "settling",
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted
                }));
            }
            if elapsed > CRAFTING_STALL_TIMEOUT {
                self.crafting = None;
                return Ok(json!({
                    "status": "failed",
                    "reason": "crafting_stalled",
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted,
                    "clicks": task.clicks
                }));
            }
        }
        if task.clicks >= MAX_CRAFTING_CLICKS {
            self.crafting = None;
            return Ok(json!({
                "status": "failed",
                "reason": "click_budget_exhausted",
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted,
                "clicks": task.clicks
            }));
        }

        let click = {
            let inventory = self.runtime.state().inventory();
            let recipes = self.runtime.state().recipes();
            plan_crafting_click(inventory, recipes, &task, remaining_crafts)
        };

        match click {
            CraftingClick::Wait => Ok(json!({
                "status": "waiting",
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted
            })),
            CraftingClick::Fail(reason) => {
                self.crafting = None;
                Ok(json!({
                    "status": "failed",
                    "reason": reason,
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted,
                    "clicks": task.clicks
                }))
            }
            CraftingClick::CraftResult
            | CraftingClick::ClickSlot(_)
            | CraftingClick::PlaceCraftingItem(_) => {
                // A plain left-click pickup, never a shift-click: vanilla's
                // QUICK_MOVE on the result slot loops until inputs run out and
                // would overshoot the requested count.
                let (slot, button, label) = match click {
                    CraftingClick::CraftResult => (0_i16, 0_i8, "craft"),
                    CraftingClick::ClickSlot(slot) => (slot, 0_i8, "click_slot"),
                    CraftingClick::PlaceCraftingItem(slot) => (slot, 1_i8, "place_ingredient"),
                    _ => unreachable!("only crafting click variants reach this arm"),
                };
                if let Err(error) = self
                    .runtime
                    .click_inventory(slot, button, SlotClickAction::Pickup, false, &[])
                    .await
                {
                    self.crafting = None;
                    return Ok(json!({
                        "status": "failed",
                        "reason": "click_rejected",
                        "error": error.to_string(),
                        "recipe": task.recipe_id.as_str(),
                        "crafted": crafted,
                        "clicks": task.clicks
                    }));
                }
                let (clicks, recipe) = match self.crafting.as_mut() {
                    Some(task) => {
                        task.clicks += 1;
                        task.last_click_at = Some(std::time::Instant::now());
                        (task.clicks, task.recipe_id.clone())
                    }
                    None => return Ok(json!({ "status": "idle" })),
                };
                let crafted_after = self.crafting_window_item_count(window_id, task.result_item_id)
                    - task.baseline_inventory_count;
                Ok(json!({
                    "status": "clicked",
                    "action": label,
                    "slot": slot,
                    "recipe": recipe,
                    "crafted": crafted_after,
                    "clicks": clicks
                }))
            }
        }
    }

    /// Return leftover grid ingredients to the player inventory, then finish.
    ///
    /// Vanilla drops crafting-grid contents into the world when the screen
    /// closes, so leftovers are quick-moved out instead of being abandoned.
    async fn finish_crafting(
        &mut self,
        task: CraftingTask,
        crafted: i32,
    ) -> Result<Value, AgentError> {
        if !self.runtime.pending_inventory_action_ids().is_empty() {
            return Ok(json!({
                "status": "settling",
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted
            }));
        }
        // A carried stack (usually the last craft's output) is deposited first
        // so a finished task never leaves an item on the cursor.
        let carried_slot = {
            let inventory = self.runtime.state().inventory();
            if inventory.cursor().is_empty() {
                None
            } else {
                let cursor = inventory.cursor().clone();
                let slots = crafting_window_slots(inventory, task.window_id)
                    .ok_or(AgentError::CraftingWindowUnavailable)?;
                let (inventory_start, inventory_end) = crafting_inventory_bounds(task.window_id);
                (inventory_start..inventory_end)
                    .find(|slot| {
                        let stack = &slots[*slot];
                        stack.is_empty()
                            || (stack.item_id == cursor.item_id
                                && stack.count + cursor.count <= stack.max_count)
                    })
                    .map(|slot| slot as i16)
            }
        };
        if let Some(slot) = carried_slot {
            if task.clicks >= MAX_CRAFTING_CLICKS {
                self.crafting = None;
                return Ok(json!({
                    "status": "failed",
                    "reason": "click_budget_exhausted",
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted,
                    "clicks": task.clicks
                }));
            }
            if let Some(last) = task.last_click_at
                && last.elapsed() < CRAFTING_CLICK_SETTLE
            {
                return Ok(json!({
                    "status": "settling",
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted
                }));
            }
            if let Err(error) = self
                .runtime
                .click_inventory(slot, 0, SlotClickAction::Pickup, false, &[])
                .await
            {
                self.crafting = None;
                return Ok(json!({
                    "status": "failed",
                    "reason": "deposit_rejected",
                    "error": error.to_string(),
                    "recipe": task.recipe_id.as_str(),
                    "crafted": crafted,
                    "clicks": task.clicks
                }));
            }
            if let Some(task) = self.crafting.as_mut() {
                task.clicks += 1;
                task.last_click_at = Some(std::time::Instant::now());
                return Ok(json!({
                    "status": "cleanup",
                    "recipe": task.recipe_id.as_str(),
                    "slot": slot,
                    "crafted": crafted,
                    "clicks": task.clicks
                }));
            }
            return Ok(json!({ "status": "idle" }));
        }

        let leftover = {
            let inventory = self.runtime.state().inventory();
            let slots = crafting_window_slots(inventory, task.window_id)
                .ok_or(AgentError::CraftingWindowUnavailable)?;
            (0..9).find_map(|cell| {
                let slot = crafting_grid_slot(task.window_id, cell)?;
                (!slots[slot].is_empty()).then_some(slot)
            })
        };
        let Some(index) = leftover else {
            self.crafting = None;
            return Ok(json!({
                "status": "done",
                "recipe": task.recipe_id.as_str(),
                "item_id": task.result_item_id,
                "crafted": crafted,
                "clicks": task.clicks
            }));
        };
        if task.clicks >= MAX_CRAFTING_CLICKS {
            self.crafting = None;
            return Ok(json!({
                "status": "failed",
                "reason": "click_budget_exhausted",
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted,
                "clicks": task.clicks
            }));
        }
        if let Some(last) = task.last_click_at
            && last.elapsed() < CRAFTING_CLICK_SETTLE
        {
            return Ok(json!({
                "status": "settling",
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted
            }));
        }
        let slot = index as i16;
        let cleanup = if task.window_id == 0 {
            self.runtime
                .click_inventory(slot, 0, SlotClickAction::Pickup, false, &[])
                .await
        } else {
            self.runtime.quick_move_inventory_slot(slot).await
        };
        if let Err(error) = cleanup {
            self.crafting = None;
            return Ok(json!({
                "status": "failed",
                "reason": "cleanup_rejected",
                "error": error.to_string(),
                "recipe": task.recipe_id.as_str(),
                "crafted": crafted,
                "clicks": task.clicks
            }));
        }
        if let Some(task) = self.crafting.as_mut() {
            task.clicks += 1;
            task.last_click_at = Some(std::time::Instant::now());
            return Ok(json!({
                "status": "cleanup",
                "recipe": task.recipe_id.as_str(),
                "slot": slot,
                "crafted": crafted,
                "clicks": task.clicks
            }));
        }
        Ok(json!({ "status": "idle" }))
    }

    fn mining_mode(&self) -> Result<MiningMode, AgentError> {
        match self.runtime.state().player().game_mode() {
            Some(GameMode::Survival) => Ok(MiningMode::Survival),
            Some(GameMode::Creative) => Ok(MiningMode::Creative),
            Some(mode) => Err(AgentError::UnsupportedMiningGameMode(format!("{mode:?}"))),
            None => Err(AgentError::GameModeUnavailable),
        }
    }

    fn player_eye_is_submerged(&self) -> Result<bool, AgentError> {
        let movement = self.runtime.kinematics().movement;
        let eye_height = if movement.sneaking { 1.27 } else { 1.62 };
        let eye_position = WorldBlockPosition::new(
            floor_to_i32(movement.x)?,
            floor_to_i32(movement.y + eye_height)?,
            floor_to_i32(movement.z)?,
        );
        let state_id = self
            .runtime
            .state()
            .world()
            .block_state(eye_position)
            .map_err(|error| AgentError::WorldQuery(error.to_string()))?
            .ok_or(AgentError::MiningEyeBlockUnavailable)?;
        Ok(self.block_table.info(state_id).is_water())
    }

    /// Snapshot inventory state without mutating predictions or consuming events.
    /// Slot item IDs are protocol registry IDs; the caller may resolve them using
    /// the server's item registry. Components are preserved verbatim.
    pub fn inventory_snapshot(&self) -> Value {
        let inventory = self.runtime.state().inventory();
        let registries = self.runtime.state().world().registries();
        let player_slots = inventory
            .player()
            .slots
            .iter()
            .enumerate()
            .map(|(slot, stack)| {
                json!({
                    "slot": slot,
                    "stack": item_stack_json(stack, registries)
                })
            })
            .collect::<Vec<_>>();
        let hotbar = (0_u8..9)
            .map(|slot| {
                json!({
                    "slot": slot,
                    "stack": inventory.hotbar_slot(slot).map(|stack| item_stack_json(stack, registries))
                })
            })
            .collect::<Vec<_>>();
        let active_window = inventory.opened_window().and_then(|window_id| {
            inventory.window(window_id).map(|window| {
                let slots = window
                    .container
                    .slots
                    .iter()
                    .enumerate()
                    .map(|(slot, stack)| {
                        json!({
                            "slot": slot,
                            "stack": item_stack_json(stack, registries)
                        })
                    })
                    .collect::<Vec<_>>();
                let properties = window
                    .properties
                    .iter()
                    .map(|(property, value)| json!({ "id": property, "value": value }))
                    .collect::<Vec<_>>();
                json!({
                    "window_id": window_id,
                    "sync_id": window.container.sync_id,
                    "revision": window.container.revision,
                    "inventory_type": window.inventory_type,
                    "inventory_type_key": window.inventory_type_key.as_deref(),
                    "title": window.title.as_ref(),
                    "properties": properties,
                    "slots": slots,
                    "cursor": item_stack_json(&window.container.cursor, registries)
                })
            })
        });

        json!({
            "player_inventory_synced": inventory.player_inventory_synced(),
            "selected_hotbar_slot": self.runtime.state().player().selected_hotbar_slot(),
            "player_slots": player_slots,
            "hotbar": hotbar,
            "offhand": inventory.offhand().map(|stack| item_stack_json(stack, registries)),
            "opened_window_id": inventory.opened_window(),
            "active_window": active_window,
            "cursor": item_stack_json(inventory.cursor(), registries),
            "pending_action_ids": self.runtime.pending_inventory_action_ids()
        })
    }

    /// Drain inventory reconciliation events and return the current snapshot.
    /// Confirmed means the authoritative slots matched the prediction; it does
    /// not mean that a separate server ACK packet exists in protocol 767.
    pub fn inventory_status(&mut self) -> Value {
        let events = self
            .runtime
            .take_inventory_action_events()
            .into_iter()
            .map(inventory_action_event_json)
            .collect::<Vec<_>>();
        json!({
            "snapshot": self.inventory_snapshot(),
            "action_events": events
        })
    }

    /// Close the currently open Vanilla container.
    ///
    /// The runtime refuses when the carried cursor stack is non-empty, because
    /// closing a ScreenHandler can drop that stack. Vanilla does not echo the
    /// client's own close-window packet; the local window state is cleared only
    /// after the packet write succeeds.
    pub async fn close_container(&mut self) -> Result<Value, AgentError> {
        self.crafting = None;
        match self.runtime.close_active_window().await? {
            Some(window_id) => Ok(json!({
                "status": "sent",
                "window_id": window_id,
                "local_state_cleared": true,
                "server_confirmed": Value::Null
            })),
            None => Ok(json!({
                "status": "unchanged",
                "reason": "no_active_window",
                "window_id": Value::Null,
                "server_confirmed": Value::Null
            })),
        }
    }

    /// Perform a normal Vanilla left- or right-button pickup in a visible
    /// ScreenHandler slot. Left-click moves the whole stack; right-click
    /// picks up/places one item according to Vanilla's cursor rules.
    ///
    /// Negative slot IDs are rejected so this tool cannot click outside the
    /// window and accidentally drop the carried cursor stack. The caller must
    /// keep processing next_update; the returned action ID is reconciled only
    /// from authoritative slot/cursor updates or the bounded timeout.
    pub async fn pickup_inventory_slot(
        &mut self,
        slot: i16,
        button: i8,
    ) -> Result<Value, AgentError> {
        if slot < 0 {
            return Err(AgentError::InvalidInventoryPickupSlot(slot));
        }
        if !(0..=1).contains(&button) {
            return Err(AgentError::InvalidInventoryPickupButton(i32::from(button)));
        }
        let creative = match self
            .runtime
            .state()
            .player()
            .game_mode()
            .ok_or(AgentError::GameModeUnavailable)?
        {
            GameMode::Survival | GameMode::Adventure => false,
            GameMode::Creative => true,
            GameMode::Spectator | GameMode::Unknown => {
                return Err(AgentError::UnsupportedInventoryPickupGameMode);
            }
        };
        let (_, action_id) = self
            .runtime
            .click_inventory_tracked(slot, button, SlotClickAction::Pickup, creative, &[])
            .await?;
        Ok(self.inventory_action_result(
            action_id,
            if button == 0 {
                "pickup_left"
            } else {
                "pickup_right"
            },
        ))
    }

    fn new_inventory_action_id(&self, before: &[u64]) -> Option<u64> {
        self.runtime
            .pending_inventory_action_ids()
            .into_iter()
            .find(|action_id| !before.contains(action_id))
    }

    fn inventory_action_result(&self, action_id: Option<u64>, operation: &str) -> Value {
        json!({
            "status": "sent",
            "operation": operation,
            "action_id": action_id,
            "reconciliation": if action_id.is_some() {
                "pending_authoritative_updates"
            } else {
                "no_observable_pending_change"
            },
            "server_accepted": Value::Null
        })
    }

    /// OpenAI-style function tool descriptors for the supported actions.
    pub fn tool_definitions() -> Vec<Value> {
        tool_definitions()
    }

    /// Send ordinary text or a vanilla slash command as the local player.
    ///
    /// Vanilla 1.21.1 uses distinct packets: plain text is an unsigned
    /// `chat_message` (valid when secure-profile enforcement is disabled),
    /// while slash-prefixed input is a `chat_command`. The result reports
    /// only the packet route and character count; it never echoes chat text,
    /// which may contain private login credentials.
    pub async fn send_chat(&self, message: &str) -> Result<Value, AgentError> {
        match prepare_chat_packet(message)? {
            ChatPacket::Command(command) => {
                let characters = command.chars().count();
                self.runtime
                    .send_packet("chat_command", &json!({ "command": command }))
                    .await?;
                Ok(json!({
                    "status": "sent",
                    "via": "chat_command",
                    "characters": characters,
                    "server_acknowledged": false
                }))
            }
            ChatPacket::Message(text) => {
                let characters = text.chars().count();
                let (timestamp, salt) = next_chat_timestamp_and_salt();
                let payload = unsigned_chat_message_payload(&text, timestamp, salt);
                self.runtime.send_packet("chat_message", &payload).await?;
                Ok(json!({
                    "status": "sent",
                    "via": "chat_message",
                    "characters": characters,
                    "signed": false,
                    "server_acknowledged": false
                }))
            }
        }
    }

    /// Dispatch one semantic tool call.
    pub async fn call_tool(&mut self, name: &str, arguments: &Value) -> Result<Value, AgentError> {
        match name {
            "observe" => Ok(self.observe()),
            "observe_entities" => {
                let radius = optional_observe_entities_radius(arguments)?;
                let hostiles_only = arguments
                    .get("hostiles_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.observe_entities(radius, hostiles_only)
            }
            "navigate_to_item" => {
                let entity_id = required_i32(arguments, "entity_id")?;
                self.start_navigation_to_item(entity_id)
            }
            "survey_terrain" => {
                let radius = optional_survey_radius(arguments)?;
                self.survey_terrain(radius)
            }
            "find_blocks" => self.find_blocks(arguments),
            "look_at_block" => {
                let block = BlockPos::new(
                    required_i32(arguments, "x")?,
                    required_i32(arguments, "y")?,
                    required_i32(arguments, "z")?,
                );
                self.look_at_block(block).await
            }
            "raycast_target" => self.raycast_target(),
            "preview_route" => {
                let waypoints = required_route_waypoints(arguments)?;
                let budget_ms = optional_preview_budget(arguments)?;
                self.preview_route(&waypoints, budget_ms)
            }
            "preview_navigation" => {
                let goal = Node::new(
                    required_i32(arguments, "x")?,
                    required_i32(arguments, "y")?,
                    required_i32(arguments, "z")?,
                );
                let budget_ms = optional_preview_budget(arguments)?;
                self.preview_navigation(goal, budget_ms)
            }
            "navigate_to" => {
                let x = required_i32(arguments, "x")?;
                let y = required_i32(arguments, "y")?;
                let z = required_i32(arguments, "z")?;
                let goal = Node::new(x, y, z);
                let parkour = match arguments.get("profile") {
                    None | Some(Value::Null) => false,
                    Some(value) => match value.as_str() {
                        Some("walk") => false,
                        Some("parkour") => true,
                        _ => return Err(AgentError::InvalidStringArgument("profile")),
                    },
                };
                if parkour {
                    self.start_navigation_parkour(goal)?;
                } else {
                    self.start_navigation(goal)?;
                }
                Ok(json!({
                    "status": "accepted",
                    "goal": node_json(goal),
                    "profile": if parkour { "parkour" } else { "walk" }
                }))
            }
            "navigate_course" => {
                let x = required_i32(arguments, "x")?;
                let y = required_i32(arguments, "y")?;
                let z = required_i32(arguments, "z")?;
                let leg = optional_course_leg(arguments)?;
                let goal = Node::new(x, y, z);
                self.start_course(goal, leg)?;
                Ok(json!({
                    "status": "accepted",
                    "goal": node_json(goal),
                    "leg_blocks": leg.unwrap_or(DEFAULT_COURSE_LEG)
                }))
            }
            "navigate_route" => {
                let waypoints = required_route_waypoints(arguments)?;
                let count = waypoints.len();
                self.start_route(waypoints)?;
                Ok(json!({ "status": "accepted", "waypoints": count }))
            }
            "cancel_navigation" => {
                Ok(json!({ "status": if self.cancel_navigation() { "cancelled" } else { "idle" } }))
            }
            "select_hotbar_slot" => {
                let slot = required_hotbar_slot(arguments)?;
                self.runtime.select_hotbar_slot(slot).await?;
                Ok(json!({ "status": "sent", "slot": slot }))
            }
            "set_player_movement_state" => {
                let sprinting = required_bool_argument(arguments, "sprinting")?;
                let sneaking = required_bool_argument(arguments, "sneaking")?;
                self.set_player_movement_state(sprinting, sneaking).await
            }
            "start_mining_block" => {
                let x = required_i32(arguments, "x")?;
                let y = required_i32(arguments, "y")?;
                let z = required_i32(arguments, "z")?;
                let face = parse_face(
                    arguments
                        .get("face")
                        .ok_or(AgentError::InvalidStringArgument("face"))?,
                )?;
                self.start_mining_block(BlockPos::new(x, y, z), face).await
            }
            "cancel_mining_block" => self.cancel_mining_block().await,
            "interact_entity" => {
                let entity_id = required_i32(arguments, "entity_id")?;
                let hand = parse_hand(
                    arguments
                        .get("hand")
                        .ok_or(AgentError::InvalidStringArgument("hand"))?,
                )?;
                self.interact_entity(entity_id, hand).await
            }
            "interact_entity_at" => {
                let entity_id = required_i32(arguments, "entity_id")?;
                let hand = parse_hand(
                    arguments
                        .get("hand")
                        .ok_or(AgentError::InvalidStringArgument("hand"))?,
                )?;
                let relative_hit = [
                    required_f32(arguments, "relative_hit_x")?,
                    required_f32(arguments, "relative_hit_y")?,
                    required_f32(arguments, "relative_hit_z")?,
                ];
                self.interact_entity_at(entity_id, hand, relative_hit).await
            }
            "interact_block" => {
                let clicked = BlockPos::new(
                    required_i32(arguments, "x")?,
                    required_i32(arguments, "y")?,
                    required_i32(arguments, "z")?,
                );
                let face = parse_face(
                    arguments
                        .get("face")
                        .ok_or(AgentError::InvalidStringArgument("face"))?,
                )?;
                let cursor = [
                    required_f32(arguments, "cursor_x")?,
                    required_f32(arguments, "cursor_y")?,
                    required_f32(arguments, "cursor_z")?,
                ];
                let inside_block = arguments
                    .get("inside_block")
                    .map(Value::as_bool)
                    .unwrap_or(Some(false))
                    .ok_or(AgentError::InvalidStringArgument("inside_block"))?;
                let hand = parse_hand(
                    arguments
                        .get("hand")
                        .ok_or(AgentError::InvalidStringArgument("hand"))?,
                )?;
                self.interact_block(clicked, face, cursor, inside_block, hand)
                    .await
            }
            "use_item" => {
                let hand = parse_hand(
                    arguments
                        .get("hand")
                        .ok_or(AgentError::InvalidStringArgument("hand"))?,
                )?;
                self.use_item(hand).await
            }
            "stop_using_item" => self.stop_using_item().await,
            "swap_offhand" => self.swap_offhand().await,
            "crafter_status" => self.crafter_status(),
            "set_crafter_slot_enabled" => {
                let slot = required_crafter_slot(arguments)?;
                let enabled = required_bool_argument(arguments, "enabled")?;
                self.set_crafter_slot_enabled(slot, enabled).await
            }
            "place_block" => {
                let clicked = BlockPos::new(
                    required_i32(arguments, "x")?,
                    required_i32(arguments, "y")?,
                    required_i32(arguments, "z")?,
                );
                let face = parse_face(
                    arguments
                        .get("face")
                        .ok_or(AgentError::InvalidStringArgument("face"))?,
                )?;
                let cursor = [
                    required_f32(arguments, "cursor_x")?,
                    required_f32(arguments, "cursor_y")?,
                    required_f32(arguments, "cursor_z")?,
                ];
                let inside_block = arguments
                    .get("inside_block")
                    .map(Value::as_bool)
                    .unwrap_or(Some(false))
                    .ok_or(AgentError::InvalidStringArgument("inside_block"))?;
                self.place_block(clicked, face, cursor, inside_block).await
            }
            "inventory_status" => Ok(self.inventory_status()),
            "craft_item" => {
                let item = arguments
                    .get("item")
                    .and_then(Value::as_str)
                    .ok_or(AgentError::InvalidStringArgument("item"))?;
                let count = arguments
                    .get("count")
                    .and_then(Value::as_i64)
                    .ok_or(AgentError::InvalidIntegerArgument("count"))?;
                let recipe = match arguments.get("recipe") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(value)) => Some(value.as_str()),
                    Some(_) => return Err(AgentError::InvalidStringArgument("recipe")),
                };
                self.start_crafting(item, count, recipe)
            }
            "close_container" => self.close_container().await,
            "pickup_inventory_slot" => {
                let slot = required_inventory_pickup_slot(arguments)?;
                let button = required_inventory_pickup_button(arguments)?;
                self.pickup_inventory_slot(slot, button).await
            }
            "quick_move_inventory_slot" => {
                let source_slot = required_i16(arguments, "source_slot")?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime.quick_move_inventory_slot(source_slot).await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "quick_move"))
            }
            "move_inventory_to_hotbar" => {
                let source_slot = required_i16(arguments, "source_slot")?;
                let hotbar_slot = required_hotbar_slot(arguments)?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime
                    .move_inventory_to_hotbar(source_slot, hotbar_slot)
                    .await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "move_to_hotbar"))
            }
            "swap_inventory_with_hotbar" => {
                let source_slot = required_i16(arguments, "source_slot")?;
                let hotbar_slot = required_hotbar_slot(arguments)?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime
                    .swap_inventory_with_hotbar(source_slot, hotbar_slot)
                    .await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "swap_with_hotbar"))
            }
            "drop_one_inventory_item" => {
                let source_slot = required_i16(arguments, "source_slot")?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime.drop_one_inventory_item(source_slot).await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "drop_one"))
            }
            "drop_inventory_stack" => {
                if !required_confirmation(arguments) {
                    return Err(AgentError::DestructiveActionNotConfirmed);
                }
                let source_slot = required_i16(arguments, "source_slot")?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime.drop_inventory_stack(source_slot).await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "drop_stack"))
            }
            "collect_matching_items" => {
                let empty_anchor_slot = required_i16(arguments, "empty_anchor_slot")?;
                let before = self.runtime.pending_inventory_action_ids();
                self.runtime
                    .collect_matching_items(empty_anchor_slot)
                    .await?;
                let action_id = self.new_inventory_action_id(&before);
                Ok(self.inventory_action_result(action_id, "collect_matching_items"))
            }
            "send_chat" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .ok_or(AgentError::InvalidStringArgument("message"))?;
                self.send_chat(message).await
            }
            _ => Err(AgentError::UnknownTool(name.to_owned())),
        }
    }
}

/// Horizontal distance between two feet-block cells.
///
/// Vertical distance is deliberately excluded from course progress: climbing a
/// staircase legitimately increases it, and counting that as a stall would stop
/// the bot halfway up.
fn horizontal_distance(a: Node, b: Node) -> f64 {
    let dx = f64::from(b.x - a.x);
    let dz = f64::from(b.z - a.z);
    (dx * dx + dz * dz).sqrt()
}

fn node_json(node: Node) -> Value {
    json!({ "x": node.x, "y": node.y, "z": node.z })
}

fn vanilla_block_state_range(block_path: &str) -> Option<(i32, i32)> {
    static RANGES: OnceLock<std::collections::HashMap<String, (i32, i32)>> = OnceLock::new();
    let ranges = RANGES.get_or_init(|| {
        let blocks: Value =
            serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/blocks.json"))
                .expect("pinned Minecraft 1.21.1 blocks.json must be valid");
        blocks
            .as_array()
            .expect("pinned blocks.json must contain an array")
            .iter()
            .filter_map(|block| {
                let name = block.get("name")?.as_str()?;
                let min = block
                    .get("minStateId")?
                    .as_i64()
                    .and_then(|value| i32::try_from(value).ok())?;
                let max = block
                    .get("maxStateId")?
                    .as_i64()
                    .and_then(|value| i32::try_from(value).ok())?;
                Some((name.to_owned(), (min, max)))
            })
            .collect()
    });
    ranges.get(block_path).copied()
}

fn parse_block_search_query(arguments: &Value) -> Result<BlockSearchQuery, AgentError> {
    let names = arguments
        .get("blocks")
        .and_then(Value::as_array)
        .filter(|names| !names.is_empty() && names.len() <= 16)
        .ok_or(AgentError::InvalidBlockNames)?;

    let mut seen = std::collections::HashSet::new();
    let mut targets = Vec::with_capacity(names.len());
    for value in names {
        let raw = value
            .as_str()
            .ok_or(AgentError::InvalidStringArgument("blocks"))?;
        let normalized = raw.trim().to_ascii_lowercase();
        let path = normalized.strip_prefix("minecraft:").unwrap_or(&normalized);
        if path.is_empty()
            || !path.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            })
        {
            return Err(AgentError::InvalidStringArgument("blocks"));
        }
        if !seen.insert(path.to_owned()) {
            continue;
        }
        let (min_state_id, max_state_id) = vanilla_block_state_range(path)
            .ok_or_else(|| AgentError::UnknownVanillaBlockName(format!("minecraft:{path}")))?;
        targets.push(NamedBlockRange {
            name: format!("minecraft:{path}"),
            min_state_id,
            max_state_id,
        });
    }
    if targets.is_empty() {
        return Err(AgentError::InvalidBlockNames);
    }

    let radius = arguments
        .get("radius")
        .map(|_| required_i32(arguments, "radius"))
        .unwrap_or(Ok(DEFAULT_BLOCK_SEARCH_RADIUS))?;
    if !(0..=MAX_BLOCK_SEARCH_RADIUS).contains(&radius) {
        return Err(AgentError::InvalidBlockSearchRadius(radius));
    }
    let y_min_offset = arguments
        .get("y_min_offset")
        .map(|_| required_i32(arguments, "y_min_offset"))
        .unwrap_or(Ok(-8))?;
    let y_max_offset = arguments
        .get("y_max_offset")
        .map(|_| required_i32(arguments, "y_max_offset"))
        .unwrap_or(Ok(8))?;
    if !(-16..=16).contains(&y_min_offset)
        || !(-16..=16).contains(&y_max_offset)
        || y_min_offset > y_max_offset
        || y_max_offset - y_min_offset > MAX_BLOCK_SEARCH_Y_SPAN
    {
        return Err(AgentError::InvalidBlockSearchVerticalRange);
    }
    let raw_limit = arguments
        .get("limit")
        .map(|_| required_i32(arguments, "limit"))
        .unwrap_or(Ok(DEFAULT_BLOCK_SEARCH_LIMIT as i32))?;
    if !(1..=MAX_BLOCK_SEARCH_LIMIT as i32).contains(&raw_limit) {
        return Err(AgentError::InvalidBlockSearchLimit(raw_limit));
    }

    Ok(BlockSearchQuery {
        targets,
        radius,
        y_min_offset,
        y_max_offset,
        limit: raw_limit as usize,
    })
}

fn scan_named_blocks<V: BlockView + ?Sized>(
    view: &V,
    position: [f64; 3],
    query: &BlockSearchQuery,
) -> Result<Value, AgentError> {
    let centre = (
        floor_to_i32(position[0])?,
        floor_to_i32(position[1])?,
        floor_to_i32(position[2])?,
    );
    let min_y = centre
        .1
        .checked_add(query.y_min_offset)
        .ok_or(AgentError::BlockSearchCoordinateOverflow)?;
    let max_y = centre
        .1
        .checked_add(query.y_max_offset)
        .ok_or(AgentError::BlockSearchCoordinateOverflow)?;
    let bounds = Bounds::around(centre, query.radius, min_y, max_y);
    let scanned_cells = bounds.cell_count();
    if scanned_cells > MAX_BLOCK_SEARCH_CELLS {
        return Err(AgentError::BlockSearchVolumeTooLarge(scanned_cells));
    }

    let ranges = query
        .targets
        .iter()
        .map(|target| (target.min_state_id, target.max_state_id))
        .collect::<Vec<_>>();
    let origin = (position[0], position[1], position[2]);
    let mut report = find_ranges_with_stats(view, bounds, origin, &ranges);
    let matches_total = report.matches.len();
    report.matches.truncate(query.limit);
    let known_cells = report.known_cells;
    let unknown_cells = report.unknown_cells;
    let blocks = report
        .matches
        .into_iter()
        .map(|block| {
            let name = query
                .targets
                .iter()
                .find(|target| (target.min_state_id..=target.max_state_id).contains(&block.state))
                .map(|target| target.name.as_str())
                .unwrap_or("minecraft:unknown");
            json!({
                "name": name,
                "state_id": block.state,
                "position": { "x": block.x, "y": block.y, "z": block.z },
                "distance_horizontal": block.distance_squared.sqrt()
            })
        })
        .collect::<Vec<_>>();

    Ok(json!({
        "status": "found",
        "centre": { "x": centre.0, "feet_y": centre.1, "z": centre.2 },
        "bounds": {
            "min": [bounds.min.0, bounds.min.1, bounds.min.2],
            "max": [bounds.max.0, bounds.max.1, bounds.max.2]
        },
        "scanned_cells": scanned_cells,
        "known_cells": known_cells,
        "unknown_cells": unknown_cells,
        "complete": unknown_cells == 0,
        "matches_total": matches_total,
        "returned": blocks.len(),
        "truncated": matches_total > blocks.len(),
        "blocks": blocks
    }))
}

fn builtin_outline_table() -> Result<&'static OutlineTable, AgentError> {
    static TABLE: OnceLock<Result<OutlineTable, String>> = OnceLock::new();
    TABLE
        .get_or_init(|| OutlineTable::builtin().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| AgentError::OutlineTable(error.clone()))
}

/// Convert a server-assigned item registry ID into the pinned vanilla ID
/// used by the outline asset. Modded items cannot match a vanilla held-item
/// predicate, so they deliberately map to None rather than reusing their raw ID.
fn vanilla_outline_held_item_id(
    stack: &ItemStack,
    registries: &RegistryStore,
) -> Result<Option<u16>, AgentError> {
    if stack.is_empty() {
        return Ok(None);
    }
    let item_registry = registries.registry("minecraft:item");
    let entry = match item_registry.and_then(|registry| registry.entry(stack.item_id)) {
        Some(entry) => entry,
        None if item_registry.is_none() && is_vanilla_item_id(stack.item_id) => {
            // Vanilla 1.21.1 item IDs are in the pinned static protocol table.
            // Unlike dynamic registries, minecraft:item is not guaranteed to
            // arrive in Configuration, so a known static ID is safe to use.
            return u16::try_from(stack.item_id)
                .map(Some)
                .map_err(|_| AgentError::RaycastItemIdOutOfRange(stack.item_id));
        }
        None => {
            let detail = item_registry.map_or_else(
                || {
                    format!(
                        "minecraft:item registry was not received for server item ID {}",
                        stack.item_id
                    )
                },
                |registry| {
                    format!(
                        "minecraft:item registry has {} entries but no entry for server item ID {}",
                        registry.len(),
                        stack.item_id
                    )
                },
            );
            return Err(AgentError::RaycastInventoryUnavailable(detail));
        }
    };
    let Some(path) = entry.key.strip_prefix("minecraft:") else {
        return Ok(None);
    };
    let vanilla_id =
        vanilla_item_id(path).ok_or(AgentError::RaycastItemIdOutOfRange(stack.item_id))?;
    u16::try_from(vanilla_id)
        .map(Some)
        .map_err(|_| AgentError::RaycastItemIdOutOfRange(stack.item_id))
}

fn vanilla_rotation_vector(yaw: f32, pitch: f32) -> Result<[f64; 3], AgentError> {
    if !yaw.is_finite() || !pitch.is_finite() {
        return Err(AgentError::InvalidLookCoordinates);
    }
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    let horizontal = pitch.cos();
    let direction = [
        -yaw.sin() * horizontal,
        -pitch.sin(),
        yaw.cos() * horizontal,
    ];
    if !direction.iter().all(|value| value.is_finite()) {
        return Err(AgentError::InvalidLookCoordinates);
    }
    Ok(direction)
}

fn ray_face_name(face: RayFace) -> &'static str {
    match face {
        RayFace::Down => "down",
        RayFace::Up => "up",
        RayFace::North => "north",
        RayFace::South => "south",
        RayFace::West => "west",
        RayFace::East => "east",
    }
}

/// Current player eye height from the pinned Vanilla 1.21.1 PlayerEntity
/// pose-dimensions table. Unknown pose IDs are rejected rather than guessed.
fn player_eye_height(pose_id: i64) -> Option<f64> {
    match pose_id {
        0 | 6..=17 => Some(1.62), // standing/default and DYING
        1 | 3 | 4 => Some(0.4),   // fall-flying, swimming, spin attack
        2 => Some(0.2),           // sleeping
        5 => Some(1.27),          // crouching
        _ => None,
    }
}

/// Invert Entity.getRotationVector / Entity.lookAt for a target point.
/// Yaw is undefined for a purely vertical target, so preserve the current yaw.
fn vanilla_look_angles(
    eye: [f64; 3],
    target: [f64; 3],
    current_yaw: f32,
) -> Result<(f32, f32, f64), AgentError> {
    if !eye
        .iter()
        .chain(target.iter())
        .all(|value| value.is_finite())
        || !current_yaw.is_finite()
    {
        return Err(AgentError::InvalidLookCoordinates);
    }

    let dx = target[0] - eye[0];
    let dy = target[1] - eye[1];
    let dz = target[2] - eye[2];
    let horizontal = dx.hypot(dz);
    let distance = horizontal.hypot(dy);
    if !distance.is_finite() {
        return Err(AgentError::InvalidLookCoordinates);
    }
    if distance <= f64::EPSILON {
        return Err(AgentError::LookTargetCoincident);
    }

    let yaw_degrees = if horizontal <= f64::EPSILON {
        f64::from(current_yaw)
    } else {
        (-dx).atan2(dz).to_degrees()
    };
    let yaw = ((yaw_degrees + 180.0).rem_euclid(360.0) - 180.0) as f32;
    let pitch = (-dy.atan2(horizontal).to_degrees()).clamp(-90.0, 90.0) as f32;
    if !yaw.is_finite() || !pitch.is_finite() {
        return Err(AgentError::InvalidLookCoordinates);
    }
    Ok((yaw, pitch, distance))
}

fn vanilla_single_state_block_state(item_path: &str) -> Option<i32> {
    static STATES: OnceLock<std::collections::HashMap<String, i32>> = OnceLock::new();
    let states = STATES.get_or_init(|| {
        let blocks: Value =
            serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/blocks.json"))
                .expect("pinned Minecraft 1.21.1 blocks.json must be valid");
        blocks
            .as_array()
            .expect("pinned blocks.json must contain an array")
            .iter()
            .filter_map(|block| {
                let name = block.get("name")?.as_str()?;
                let min = block.get("minStateId")?.as_i64()?;
                let max = block.get("maxStateId")?.as_i64()?;
                if min != max {
                    return None;
                }
                let default_state = block
                    .get("defaultState")?
                    .as_i64()
                    .and_then(|value| i32::try_from(value).ok())?;
                Some((name.to_owned(), default_state))
            })
            .collect()
    });
    states.get(item_path).copied()
}

fn adjacent_block(clicked: BlockPos, face: Face) -> Result<BlockPos, AgentError> {
    let (dx, dy, dz) = match face {
        Face::Down => (0, -1, 0),
        Face::Up => (0, 1, 0),
        Face::North => (0, 0, -1),
        Face::South => (0, 0, 1),
        Face::West => (-1, 0, 0),
        Face::East => (1, 0, 0),
    };
    Ok(BlockPos::new(
        clicked
            .x
            .checked_add(dx)
            .ok_or(AgentError::PlacementCoordinateOverflow)?,
        clicked
            .y
            .checked_add(dy)
            .ok_or(AgentError::PlacementCoordinateOverflow)?,
        clicked
            .z
            .checked_add(dz)
            .ok_or(AgentError::PlacementCoordinateOverflow)?,
    ))
}

fn validate_placement_hit(face: Face, cursor: [f64; 3]) -> Result<(), AgentError> {
    const EPSILON: f64 = 1.0e-4;
    if cursor
        .iter()
        .any(|value| !value.is_finite() || *value < 0.0 || *value > 1.0)
    {
        return Err(AgentError::InvalidPlacementHit);
    }
    let on_face = match face {
        Face::Down => cursor[1] <= EPSILON,
        Face::Up => (cursor[1] - 1.0).abs() <= EPSILON,
        Face::North => cursor[2] <= EPSILON,
        Face::South => (cursor[2] - 1.0).abs() <= EPSILON,
        Face::West => cursor[0] <= EPSILON,
        Face::East => (cursor[0] - 1.0).abs() <= EPSILON,
    };
    if on_face {
        Ok(())
    } else {
        Err(AgentError::InvalidPlacementHit)
    }
}

fn placement_hit_distance(
    player_x: f64,
    feet_y: f64,
    player_z: f64,
    sneaking: bool,
    clicked: BlockPos,
    cursor: [f64; 3],
) -> Result<f64, AgentError> {
    if !player_x.is_finite() || !feet_y.is_finite() || !player_z.is_finite() {
        return Err(AgentError::PlayerPositionUnavailable);
    }
    let eye_height = if sneaking { 1.27 } else { 1.62 };
    let dx = f64::from(clicked.x) + cursor[0] - player_x;
    let dy = f64::from(clicked.y) + cursor[1] - (feet_y + eye_height);
    let dz = f64::from(clicked.z) + cursor[2] - player_z;
    Ok((dx.mul_add(dx, dy.mul_add(dy, dz * dz))).sqrt())
}

fn required_f32(arguments: &Value, name: &'static str) -> Result<f32, AgentError> {
    arguments
        .get(name)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or(AgentError::InvalidNumberArgument(name))
}

/// Enumerate legal interaction positions around a mining target.
///
/// This is deliberately separated from AgentSession so geometry and reach
/// filtering can be tested against a deterministic GridWorld without a server.
fn mining_approach_goals<V: BlockView + ?Sized>(
    view: &V,
    table: &BlockTable,
    sneaking: bool,
    target: BlockPos,
    reach: f64,
) -> Result<Vec<Node>, AgentError> {
    if !reach.is_finite() || reach <= 0.15 {
        return Err(AgentError::MiningApproachUnavailable(
            "interaction reach is too small".to_owned(),
        ));
    }
    let mut navigator = Navigator::with_options(
        view,
        table,
        NavOptions {
            time_budget: Some(std::time::Duration::from_millis(100)),
            ..NavOptions::default()
        },
    );

    // The volume is bounded by interaction reach horizontally and four
    // blocks vertically. Every candidate uses the same collision and support
    // checks as movement planning; no air or unloaded cell is inferred as floor.
    let radius = reach.ceil().clamp(1.0, 8.0) as i32 + 1;
    let min_x = target.x.saturating_sub(radius);
    let max_x = target.x.saturating_add(radius);
    let min_z = target.z.saturating_sub(radius);
    let max_z = target.z.saturating_add(radius);
    let min_y = target.y.saturating_sub(4);
    let max_y = target.y.saturating_add(2);
    let mut goals = Vec::new();

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            for z in min_z..=max_z {
                let candidate = Node::new(x, y, z);
                if !navigator.is_standable(candidate) {
                    continue;
                }
                let Some(feet) = navigator.feet_position(candidate) else {
                    continue;
                };
                let distance = mining_target_distance(feet[0], feet[1], feet[2], sneaking, target)?;
                // Keep a small margin for pose and collision offsets. The live
                // range and Vanilla outline raycast are checked again on arrival.
                if distance <= reach - 0.15 {
                    goals.push(candidate);
                }
            }
        }
    }

    if goals.is_empty() {
        return Err(AgentError::MiningApproachUnavailable(
            "no loaded, standable position is within mining reach".to_owned(),
        ));
    }
    goals.sort_unstable();
    goals.dedup();
    Ok(goals)
}

fn mining_interaction_reach(mode: MiningMode) -> f64 {
    match mode {
        MiningMode::Creative => 5.0,
        MiningMode::Survival => 4.5,
        MiningMode::Adventure | MiningMode::Spectator => 0.0,
    }
}

fn mining_target_distance(
    x: f64,
    feet_y: f64,
    z: f64,
    sneaking: bool,
    target: BlockPos,
) -> Result<f64, AgentError> {
    if !x.is_finite() || !feet_y.is_finite() || !z.is_finite() {
        return Err(AgentError::PlayerPositionUnavailable);
    }
    let eye_height = if sneaking { 1.27 } else { 1.62 };
    let dx = f64::from(target.x) + 0.5 - x;
    let dy = f64::from(target.y) + 0.5 - (feet_y + eye_height);
    let dz = f64::from(target.z) + 0.5 - z;
    Ok((dx.mul_add(dx, dy.mul_add(dy, dz * dz))).sqrt())
}

fn floor_to_i32(value: f64) -> Result<i32, AgentError> {
    if !value.is_finite() || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
        return Err(AgentError::PlayerPositionUnavailable);
    }
    Ok(value.floor() as i32)
}

fn parse_face(value: &Value) -> Result<Face, AgentError> {
    match value.as_str() {
        Some("down") => Ok(Face::Down),
        Some("up") => Ok(Face::Up),
        Some("north") => Ok(Face::North),
        Some("south") => Ok(Face::South),
        Some("west") => Ok(Face::West),
        Some("east") => Ok(Face::East),
        _ => Err(AgentError::InvalidStringArgument("face")),
    }
}

fn parse_hand(value: &Value) -> Result<Hand, AgentError> {
    match value.as_str() {
        Some("main") => Ok(Hand::Main),
        Some("off") => Ok(Hand::Off),
        _ => Err(AgentError::InvalidStringArgument("hand")),
    }
}

fn hand_name(hand: Hand) -> &'static str {
    match hand {
        Hand::Main => "main",
        Hand::Off => "off",
    }
}

fn block_interaction_reach(mode: GameMode) -> Result<f64, AgentError> {
    match mode {
        GameMode::Survival | GameMode::Adventure | GameMode::Spectator => Ok(4.5),
        GameMode::Creative => Ok(5.0),
        GameMode::Unknown => Err(AgentError::GameModeUnavailable),
    }
}

fn face_name(face: Face) -> &'static str {
    match face {
        Face::Down => "down",
        Face::Up => "up",
        Face::North => "north",
        Face::South => "south",
        Face::West => "west",
        Face::East => "east",
    }
}

fn block_pos_json(position: BlockPos) -> Value {
    json!({ "x": position.x, "y": position.y, "z": position.z })
}

fn mining_update_json(update: &MiningUpdate) -> Value {
    let packets = update
        .packets
        .iter()
        .map(|packet| {
            json!({
                "status": packet.status.id(),
                "position": block_pos_json(packet.position),
                "face": face_name(packet.face),
                "sequence": packet.sequence
            })
        })
        .collect::<Vec<_>>();
    json!({
        "packets": packets,
        "local_break": update.local_break.map(block_pos_json),
        "progress": update.progress,
        "completed": update.completed
    })
}

fn optional_observe_entities_radius(arguments: &Value) -> Result<f64, AgentError> {
    let Some(value) = arguments.get("radius") else {
        return Ok(32.0);
    };
    let radius = value
        .as_f64()
        .ok_or(AgentError::InvalidNumberArgument("radius"))?;
    if !radius.is_finite() || !(0.0..=128.0).contains(&radius) {
        return Err(AgentError::InvalidNumberArgument("radius"));
    }
    Ok(radius)
}

/// World-axis bearing matching vanilla: -Z is north, +Z south, -X west, +X east.
const VANILLA_ENTITY_INTERACTION_RANGE_ATTRIBUTE: &str =
    "minecraft:player.entity_interaction_range";
const VANILLA_DEFAULT_ENTITY_INTERACTION_RANGE: f64 = 3.0;

/// Resolve the pinned 1.21.1 attribute ID from the same catalogue used by
/// mining attribute capture. AttributeState already contains the server's
/// effective base and modifiers; the default is used only before attributes
/// have been synchronized.
fn player_entity_interaction_range(
    attributes: &std::collections::BTreeMap<i32, mcagent_core::entity::AttributeState>,
) -> Result<f64, AgentError> {
    static ATTRIBUTE_ID: OnceLock<i32> = OnceLock::new();
    let attribute_id = *ATTRIBUTE_ID.get_or_init(|| {
        let values: Value = serde_json::from_str(include_str!(
            "../../../mcagent/data/pc/1.21.1/attributes.json"
        ))
        .expect("pinned 1.21.1 attribute catalogue must be valid JSON");
        values
            .as_array()
            .expect("pinned attribute catalogue must be an array")
            .iter()
            .position(|entry| {
                entry.get("resource").and_then(Value::as_str)
                    == Some(VANILLA_ENTITY_INTERACTION_RANGE_ATTRIBUTE)
            })
            .and_then(|index| i32::try_from(index).ok())
            .expect("pinned entity interaction range attribute must exist")
    });
    let reach = attributes
        .get(&attribute_id)
        .map(mcagent_core::entity::AttributeState::value)
        .unwrap_or(VANILLA_DEFAULT_ENTITY_INTERACTION_RANGE);
    if !reach.is_finite() || !(0.0..=64.0).contains(&reach) {
        return Err(AgentError::InvalidEntityInteractionRange);
    }
    Ok(reach)
}

/// Conservative sufficient range test: the tracked entity's feet/origin lies
/// within its Vanilla bounding box, so distance to the origin cannot be less
/// than distance to that box. This can reject edge-of-box hits, never expand
/// vanilla reach.
fn validate_entity_interaction_hit(relative_hit: [f32; 3]) -> Result<(), AgentError> {
    if relative_hit.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(AgentError::InvalidEntityInteractionHit)
    }
}

fn entity_interaction_origin_distance(eye: [f64; 3], target: [f64; 3]) -> Result<f64, AgentError> {
    if eye
        .iter()
        .chain(target.iter())
        .any(|value| !value.is_finite())
    {
        return Err(AgentError::InvalidLookCoordinates);
    }
    let distance = (0..3)
        .map(|axis| {
            let delta = eye[axis] - target[axis];
            delta * delta
        })
        .sum::<f64>()
        .sqrt();
    if !distance.is_finite() {
        return Err(AgentError::InvalidLookCoordinates);
    }
    Ok(distance)
}

fn world_bearing(dx: f64, dz: f64) -> &'static str {
    if dx.abs() >= dz.abs() {
        if dx >= 0.0 { "east" } else { "west" }
    } else if dz >= 0.0 {
        "south"
    } else {
        "north"
    }
}

/// Known hostile mob type keys in the vanilla 1.21.1 entity_type registry.
/// Used only as a convenience hint; the type name itself is read from the
/// synchronized registry, never inferred from a numeric id.
fn is_hostile_entity_name(name: &str) -> bool {
    matches!(
        name,
        "minecraft:creeper"
            | "minecraft:zombie"
            | "minecraft:zombie_villager"
            | "minecraft:skeleton"
            | "minecraft:wither_skeleton"
            | "minecraft:stray"
            | "minecraft:spider"
            | "minecraft:cave_spider"
            | "minecraft:enderman"
            | "minecraft:zombified_piglin"
            | "minecraft:piglin"
            | "minecraft:piglin_brute"
            | "minecraft:blaze"
            | "minecraft:ghast"
            | "minecraft:magma_cube"
            | "minecraft:slime"
            | "minecraft:husk"
            | "minecraft:drowned"
            | "minecraft:phantom"
            | "minecraft:vex"
            | "minecraft:evoker"
            | "minecraft:vindicator"
            | "minecraft:pillager"
            | "minecraft:ravager"
            | "minecraft:warden"
            | "minecraft:ender_dragon"
            | "minecraft:wither"
    )
}

fn optional_survey_radius(arguments: &Value) -> Result<i32, AgentError> {
    let Some(value) = arguments.get("radius") else {
        return Ok(3);
    };
    let radius = value
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(AgentError::InvalidIntegerArgument("radius"))?;
    if !(0..=8).contains(&radius) {
        return Err(AgentError::InvalidSurveyRadius(radius));
    }
    Ok(radius)
}

fn column_kind_index(kind: ColumnKind) -> usize {
    match kind {
        ColumnKind::Unknown => 0,
        ColumnKind::Air => 1,
        ColumnKind::Solid => 2,
        ColumnKind::Water => 3,
        ColumnKind::Lava => 4,
        ColumnKind::Hazard => 5,
    }
}

fn column_kind_name(kind: ColumnKind) -> &'static str {
    match kind {
        ColumnKind::Unknown => "unknown",
        ColumnKind::Air => "air",
        ColumnKind::Solid => "solid",
        ColumnKind::Water => "water",
        ColumnKind::Lava => "lava",
        ColumnKind::Hazard => "hazard",
    }
}

fn terrain_column_json(column: Column) -> Value {
    json!({
        "offset": { "x": column.dx, "z": column.dz },
        "position": { "x": column.x, "z": column.z },
        "kind": column_kind_name(column.kind),
        "climbable": column.climbable,
        "surface_y": column.surface,
        "surface_kind": column.surface_kind.map(column_kind_name),
        "standable": column.standable,
        "drop": column.drop,
        "has_floor": column.has_floor(),
        "is_pit": column.is_pit(),
        "is_step_up": column.is_step_up()
    })
}

fn item_stack_json(stack: &ItemStack, registries: &RegistryStore) -> Value {
    let item_name = if stack.is_empty() {
        None
    } else {
        registries
            .registry_entry("minecraft:item", stack.item_id)
            .map(|entry| entry.key.clone())
    };
    json!({
        "item_id": if stack.is_empty() { Value::Null } else { json!(stack.item_id) },
        "item_name": item_name,
        "count": stack.count,
        "max_count": stack.max_count,
        "empty": stack.is_empty(),
        "added_components": &stack.added_components,
        "removed_components": stack.removed_components.iter().collect::<Vec<_>>()
    })
}

fn item_entity_stack_json(stack: &ItemStack, registries: &RegistryStore) -> Value {
    let mut value = item_stack_json(stack, registries);
    if !stack.is_empty() && value["item_name"].is_null() {
        value["item_name"] = vanilla_item_name(stack.item_id).map_or(Value::Null, Value::String);
    }
    value
}

fn inventory_action_event_json(event: InventoryActionEvent) -> Value {
    let resolution = match event.resolution {
        InventoryActionResolution::Confirmed => "confirmed",
        InventoryActionResolution::Corrected => "corrected",
        InventoryActionResolution::Invalidated => "invalidated",
        InventoryActionResolution::Unconfirmed => "unconfirmed",
    };
    let reason = event.reason.map(|reason| match reason {
        InventoryActionInvalidation::WindowReplaced => "window_replaced",
        InventoryActionInvalidation::WindowClosed => "window_closed",
        InventoryActionInvalidation::Timeout => "timeout",
    });
    json!({
        "action_id": event.action_id,
        "sync_id": event.sync_id,
        "resolution": resolution,
        "revision": event.revision,
        "changed_slots": event.changed_slots,
        "mismatched_slots": event.mismatched_slots,
        "cursor_mismatch": event.cursor_mismatch,
        "reason": reason
    })
}

fn required_i16(arguments: &Value, name: &'static str) -> Result<i16, AgentError> {
    arguments
        .get(name)
        .and_then(Value::as_i64)
        .and_then(|value| i16::try_from(value).ok())
        .ok_or(AgentError::InvalidIntegerArgument(name))
}

fn required_hotbar_slot(arguments: &Value) -> Result<u8, AgentError> {
    let raw = required_i32(arguments, "slot")?;
    let slot = u8::try_from(raw).map_err(|_| AgentError::InvalidHotbarSlot(raw))?;
    if slot > 8 {
        return Err(AgentError::InvalidHotbarSlot(i32::from(slot)));
    }
    Ok(slot)
}

fn required_bool_argument(arguments: &Value, name: &'static str) -> Result<bool, AgentError> {
    arguments
        .get(name)
        .and_then(Value::as_bool)
        .ok_or(AgentError::InvalidBooleanArgument(name))
}

fn required_crafter_slot(arguments: &Value) -> Result<u8, AgentError> {
    let raw = required_i32(arguments, "slot")?;
    let slot = u8::try_from(raw).ok().filter(|slot| *slot < 9);
    slot.ok_or(AgentError::InvalidCrafterSlot(raw))
}

fn required_inventory_pickup_slot(arguments: &Value) -> Result<i16, AgentError> {
    let slot = required_i16(arguments, "slot")?;
    if slot < 0 {
        return Err(AgentError::InvalidInventoryPickupSlot(slot));
    }
    Ok(slot)
}

fn required_inventory_pickup_button(arguments: &Value) -> Result<i8, AgentError> {
    match required_i32(arguments, "button")? {
        0 => Ok(0),
        1 => Ok(1),
        button => Err(AgentError::InvalidInventoryPickupButton(button)),
    }
}

fn required_confirmation(arguments: &Value) -> bool {
    arguments.get("confirm").and_then(Value::as_bool) == Some(true)
}

fn optional_course_leg(arguments: &Value) -> Result<Option<i32>, AgentError> {
    match arguments.get("leg_blocks") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let leg = value
                .as_i64()
                .and_then(|raw| i32::try_from(raw).ok())
                .ok_or(AgentError::InvalidCourseLeg(0))?;
            if !(1..=8).contains(&leg) {
                return Err(AgentError::InvalidCourseLeg(leg));
            }
            Ok(Some(leg))
        }
    }
}

fn optional_preview_budget(arguments: &Value) -> Result<u64, AgentError> {
    let budget_ms = match arguments.get("budget_ms") {
        None => 1_500_u64,
        Some(value) => value
            .as_i64()
            .and_then(|number| u64::try_from(number).ok())
            .ok_or(AgentError::InvalidIntegerArgument("budget_ms"))?,
    };
    if !(250..=3_000).contains(&budget_ms) {
        return Err(AgentError::InvalidIntegerArgument("budget_ms"));
    }
    Ok(budget_ms)
}

/// Parse `waypoints: [{x,y,z}, ...]` into feet-block nodes.
///
/// Closed on purpose: an unknown key or a non-integer coordinate is an error, not
/// a silently dropped leg. A route that quietly loses a waypoint is worse than a
/// route that refuses to start, because the bot then runs a course that is not
/// the course the caller asked for.
fn required_route_waypoints(arguments: &Value) -> Result<Vec<Node>, AgentError> {
    let list = arguments.get("waypoints").and_then(Value::as_array).ok_or(
        AgentError::InvalidRouteWaypoints {
            got: 0,
            max: MAX_ROUTE_WAYPOINTS,
        },
    )?;
    if list.is_empty() || list.len() > MAX_ROUTE_WAYPOINTS {
        return Err(AgentError::InvalidRouteWaypoints {
            got: list.len(),
            max: MAX_ROUTE_WAYPOINTS,
        });
    }
    let mut waypoints = Vec::with_capacity(list.len());
    for entry in list {
        let object = entry.as_object().ok_or(AgentError::InvalidRouteWaypoints {
            got: list.len(),
            max: MAX_ROUTE_WAYPOINTS,
        })?;
        if object
            .keys()
            .any(|key| !matches!(key.as_str(), "x" | "y" | "z"))
        {
            return Err(AgentError::InvalidRouteWaypoints {
                got: list.len(),
                max: MAX_ROUTE_WAYPOINTS,
            });
        }
        waypoints.push(Node::new(
            required_i32(entry, "x")?,
            required_i32(entry, "y")?,
            required_i32(entry, "z")?,
        ));
    }
    Ok(waypoints)
}

fn required_i32(arguments: &Value, name: &'static str) -> Result<i32, AgentError> {
    arguments
        .get(name)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(AgentError::InvalidIntegerArgument(name))
}

/// Strict, closed schemas prevent misspelled fields from being silently ignored.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "survey_terrain",
                "description": "Read a bounded square of terrain around the player using vanilla collision shapes. Reports surface heights, pits, steps, water, lava, hazards and unknown/unloaded columns. This is observation only and does not decide or execute movement.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "radius": {
                            "type": "integer",
                            "minimum": 0,
                            "maximum": 8,
                            "description": "Survey radius in blocks; defaults to 3."
                        }
                    },
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "observe",
                "description": "Read synchronized player status and the active navigation task.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "send_chat",
                "description": "Send ordinary text or a slash command as the local player. Plain text uses the 1.21.1 unsigned chat_message packet; slash-prefixed input uses chat_command. Returns packet-route metadata only and never echoes message contents, which may contain login credentials.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "message": {
                            "type": "string",
                            "description": "Plain chat text or a slash-prefixed server command."
                        }
                    },
                    "required": ["message"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "observe_entities",
                "description": "Read nearby entities tracked from vanilla 1.21.1 Play packets. Read-only: sends no packets and makes no movement decision. Reports type/name, position, distance, bearing, velocity and hostile hint. Item entities include their dropped item stack and item name when known, so the caller can decide which drops to approach. Set hostiles_only=true to return only known hostile mobs, sorted nearest-first.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "radius": {
                            "type": "number",
                            "minimum": 0,
                            "maximum": 128,
                            "default": 32,
                            "description": "Maximum horizontal distance in blocks; defaults to 32."
                        },
                        "hostiles_only": {
                            "type": "boolean",
                            "default": false,
                            "description": "When true, return only known hostile mobs."
                        }
                    },
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "navigate_to_item",
                "description": "Approach a dropped item reported by observe_entities. Plans toward any reachable standable cell within the pickup envelope instead of treating the floating item coordinate as a feet-block destination. It may allow a fall of up to eight blocks when synchronized health is at least 10 health points; otherwise the standard three-block limit applies. Verify the pickup afterward with inventory_status.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "entity_id": {
                            "type": "integer",
                            "description": "entity_id of a dropped item from the latest observe_entities snapshot."
                        }
                    },
                    "required": ["entity_id"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "raycast_target",
                "description": "Read the current camera ray against Vanilla 1.21.1 block OUTLINE shapes. Uses the synchronized player pose, eye height, main-hand and off-hand item context, and the current survival/creative reach. Returns the first hit block, point, face and distance, or a complete miss. This is read-only: it does not rotate, mine, place or interact. Fluids are excluded. Unloaded cells and outline states requiring unsupported world/context behavior return explicit errors rather than guessed hits.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "look_at_block",
                "description": "Turn the local camera toward the centre of a loaded, non-air block using the current Vanilla 1.21.1 player pose and eye height. Sends only the normal look movement update. It does not raycast block outline shapes, verify line of sight, choose a hit face, or interact with the block. Cannot run while navigation or mining is active.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Target block X coordinate." },
                        "y": { "type": "integer", "description": "Target block Y coordinate." },
                        "z": { "type": "integer", "description": "Target block Z coordinate." }
                    },
                    "required": ["x", "y", "z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "find_blocks",
                "description": "Find named Vanilla 1.21.1 block types in a bounded loaded-world volume. Returns exact coordinates nearest-first plus known/unknown cell counts and a complete flag, so an incomplete zero-match search is not mistaken for absence. Unloaded cells are skipped, never treated as air. This is read-only: it does not navigate, mine, or interact.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "blocks": {
                            "type": "array",
                            "items": { "type": "string", "pattern": "^(minecraft:)?[a-z0-9_]+$" },
                            "minItems": 1,
                            "maxItems": 16
                        },
                        "radius": { "type": "integer", "minimum": 0, "maximum": 12, "default": 8 },
                        "y_min_offset": { "type": "integer", "minimum": -16, "maximum": 16, "default": -8 },
                        "y_max_offset": { "type": "integer", "minimum": -16, "maximum": 16, "default": 8 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 64, "default": 32 }
                    },
                    "required": ["blocks"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "preview_route",
                "description": "Read-only sequential preview of an ordered waypoint route. Plans each leg from the continuous position, velocity and on-ground state produced by replaying the previous leg with the real executor. Use this to verify route hand-offs rather than assuming every waypoint in one static A* path remains easy to replan after arrival. Sends no movement packets.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "waypoints": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 512,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "x": { "type": "integer" },
                                    "y": { "type": "integer" },
                                    "z": { "type": "integer" }
                                },
                                "required": ["x", "y", "z"],
                                "additionalProperties": false
                            }
                        },
                        "budget_ms": {
                            "type": "integer",
                            "minimum": 250,
                            "maximum": 3000,
                            "default": 1500
                        }
                    },
                    "required": ["waypoints"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "preview_navigation",
                "description": "Read-only preview of a physically verified route from the current authoritative player position and velocity to a feet-block goal. Uses live loaded 1.21.1 collision geometry and returns raw path nodes; sends no movement and does not replace an active task. Unknown terrain is never treated as air. A bounded planning timeout is reported separately from an unreachable goal.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Destination block X coordinate." },
                        "y": { "type": "integer", "description": "Destination feet-block Y coordinate." },
                        "z": { "type": "integer", "description": "Destination block Z coordinate." },
                        "budget_ms": {
                            "type": "integer",
                            "minimum": 250,
                            "maximum": 3000,
                            "default": 1500,
                            "description": "Bounded wall-clock planning budget in milliseconds."
                        }
                    },
                    "required": ["x", "y", "z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "navigate_to",
                "description": "Navigate to one feet-block destination using loaded vanilla 1.21.1 world data. Give only the destination: the A* planner finds the whole route itself, tick by tick, and keeps its frontier while waiting for unloaded chunks. It plans once and does not replan unless the server corrects the position, the player gets stuck, or the world changes. profile=parkour enables exact input-space jumps for gaps the named strategies cannot clear.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Destination block X coordinate." },
                        "y": { "type": "integer", "description": "Destination feet-block Y coordinate." },
                        "z": { "type": "integer", "description": "Destination block Z coordinate." },
                        "profile": {
                            "type": "string",
                            "enum": ["walk", "parkour"],
                            "description": "walk (default) or parkour (exact jump search, plan while walking)."
                        }
                    },
                    "required": ["x", "y", "z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "navigate_course",
                "description": "Walk to a destination without being told every step: each arrival plans the next short leg toward the goal on freshly loaded chunks, so a long walk costs one tool call instead of dozens. Use this for distances beyond a few blocks when you do not already know a waypoint list. Stops and reports if no leg makes progress. It does not decide anything: you name the destination.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Destination block X coordinate." },
                        "y": { "type": "integer", "description": "Destination feet-block Y coordinate." },
                        "z": { "type": "integer", "description": "Destination block Z coordinate." },
                        "leg_blocks": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 8,
                            "default": 6,
                            "description": "Longest auto-advance leg in blocks. Shorter replans more often."
                        }
                    },
                    "required": ["x", "y", "z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "navigate_route",
                "description": "Run a whole ordered list of feet-block waypoints in one call. Each leg is armed automatically the tick the previous one lands, so a parkour course or a long walk costs one tool call instead of one per waypoint. The bot still does not decide anything: it only executes the waypoints given. Stops at the first leg that fails and reports it.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "waypoints": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 512,
                            "description": "Ordered feet-block waypoints, last one is the final goal.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "x": { "type": "integer", "description": "Feet-block X coordinate." },
                                    "y": { "type": "integer", "description": "Feet-block Y coordinate." },
                                    "z": { "type": "integer", "description": "Feet-block Z coordinate." }
                                },
                                "required": ["x", "y", "z"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["waypoints"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "cancel_navigation",
                "description": "Cancel the current route without sending another movement input.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "select_hotbar_slot",
                "description": "Select one of the nine vanilla hotbar slots.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "slot": { "type": "integer", "minimum": 0, "maximum": 8 }
                    },
                    "required": ["slot"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "set_player_movement_state",
                "description": "Set the local player's normal Vanilla sprint and sneak action flags without moving. State changes are rejected while navigation or mining owns movement. The returned state is the client's movement tracker, not a server acknowledgement; inspect observe for the latest local flags.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "sprinting": { "type": "boolean", "description": "Whether to request the normal start/stop sprint action." },
                        "sneaking": { "type": "boolean", "description": "Whether to request the normal start/stop sneak action." }
                    },
                    "required": ["sprinting", "sneaking"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "start_mining_block",
                "description": "Start vanilla block breaking for a loaded, breakable target. If it is out of reach, the supplied face is not trusted: automatically plan and walk to the cheapest reachable standable position within interaction range, re-aim at the target and require an exact Vanilla outline raycast hit to resolve the actual face before starting. While approaching, keep calling tick() and next_update(); unsupported Adventure/Spectator modes are rejected.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Target block X." },
                        "y": { "type": "integer", "description": "Target block Y." },
                        "z": { "type": "integer", "description": "Target block Z." },
                        "face": {
                            "type": "string",
                            "enum": ["down", "up", "north", "south", "west", "east"]
                        }
                    },
                    "required": ["x", "y", "z", "face"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "cancel_mining_block",
                "description": "Abort the active block-breaking action using the vanilla ABORT_DESTROY_BLOCK packet.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "interact_block",
                "description": "Right-click a loaded block with the chosen hand. Used for buttons, levers, doors, containers, stations and other block interactions. Supply the host camera raycast hit face and normalized hit point. This sends the vanilla interaction packet; the server decides the block behavior.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Clicked block X." },
                        "y": { "type": "integer", "description": "Clicked block Y." },
                        "z": { "type": "integer", "description": "Clicked block Z." },
                        "face": {
                            "type": "string",
                            "enum": ["down", "up", "north", "south", "west", "east"]
                        },
                        "cursor_x": { "type": "number", "minimum": 0, "maximum": 1 },
                        "cursor_y": { "type": "number", "minimum": 0, "maximum": 1 },
                        "cursor_z": { "type": "number", "minimum": 0, "maximum": 1 },
                        "inside_block": { "type": "boolean" },
                        "hand": { "type": "string", "enum": ["main", "off"] }
                    },
                    "required": ["x", "y", "z", "face", "cursor_x", "cursor_y", "cursor_z", "hand"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "interact_entity",
                "description": "Right-click a currently tracked entity with the chosen hand using Vanilla's normal interact form. The host must provide an entity selected by the current camera-targeting layer. The client rejects self, stale and out-of-range targets using the synchronized player entity_interaction_range attribute (Vanilla default 3.0); entity type names are optional metadata, not packet prerequisites. The server remains authoritative. Use interact_entity_at when the target's clicked body part matters.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "entity_id": { "type": "integer", "description": "Entity ID from the current synchronized observe_entities snapshot and camera target." },
                        "hand": { "type": "string", "enum": ["main", "off"] }
                    },
                    "required": ["entity_id", "hand"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "interact_entity_at",
                "description": "Right-click a currently tracked entity at a specific body-part hit using Vanilla's interact-at form. The host must supply the hit offset from the entity origin, in world-axis coordinates (not an absolute world position), from its current entity raycast. This is required for part-sensitive entities such as armor stands. The client rejects self, stale and out-of-range targets using synchronized player state; the server remains authoritative. No line-of-sight test is performed by this tool.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "entity_id": { "type": "integer", "description": "Entity ID from the current synchronized entity snapshot and camera target." },
                        "hand": { "type": "string", "enum": ["main", "off"] },
                        "relative_hit_x": { "type": "number", "description": "Hit X offset from the entity origin, in world-axis coordinates." },
                        "relative_hit_y": { "type": "number", "description": "Hit Y offset from the entity origin, in world-axis coordinates." },
                        "relative_hit_z": { "type": "number", "description": "Hit Z offset from the entity origin, in world-axis coordinates." }
                    },
                    "required": ["entity_id", "hand", "relative_hit_x", "relative_hit_y", "relative_hit_z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "crafter_status",
                "description": "Read the active Vanilla 1.21.1 Crafter's nine slot-enable properties and triggered state. Each slot is true, false or null until its property arrives; triggered remains null until all ten properties are synchronized.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "set_crafter_slot_enabled",
                "description": "Enable or disable one empty input slot in the active Vanilla 1.21.1 Crafter menu. Requires the slot's server-synchronized property and an empty slot; the subsequent server property update, not the packet write, confirms a changed state.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "slot": { "type": "integer", "minimum": 0, "maximum": 8 },
                        "enabled": { "type": "boolean" }
                    },
                    "required": ["slot", "enabled"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "use_item",
                "description": "Use the selected item once in the main or off hand at the player's current rotation. Long-duration uses can later be released with stop_using_item.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "hand": { "type": "string", "enum": ["main", "off"] }
                    },
                    "required": ["hand"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "stop_using_item",
                "description": "Release the currently held item-use action, such as bow draw, eating, or shield use.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "swap_offhand",
                "description": "Swap the currently selected main-hand stack with the offhand using Vanilla's SWAP_ITEM_WITH_OFFHAND player action. Requires the complete synchronized player inventory. The result reports packet sent and the before-state; use inventory_status to observe authoritative server slot updates.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "place_block",
                "description": "Place a simple single-state vanilla block from the selected main hand onto a camera-raycast block face. Supply the normalized hit point within the clicked block. Complex stateful blocks such as slabs, stairs, doors and logs are rejected until their vanilla placement-state resolver exists. The result reports packet sent, not server confirmation.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Clicked block X." },
                        "y": { "type": "integer", "description": "Clicked block Y." },
                        "z": { "type": "integer", "description": "Clicked block Z." },
                        "face": {
                            "type": "string",
                            "enum": ["down", "up", "north", "south", "west", "east"]
                        },
                        "cursor_x": { "type": "number", "minimum": 0, "maximum": 1 },
                        "cursor_y": { "type": "number", "minimum": 0, "maximum": 1 },
                        "cursor_z": { "type": "number", "minimum": 0, "maximum": 1 },
                        "inside_block": { "type": "boolean" }
                    },
                    "required": ["x", "y", "z", "face", "cursor_x", "cursor_y", "cursor_z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "inventory_status",
                "description": "Read player and open-container inventory state; also drain inventory prediction reconciliation events.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "close_container",
                "description": "Close the active non-player Vanilla container screen. The cursor must be empty; otherwise the action is refused to prevent Vanilla from dropping the carried item when the screen closes. If no container is open, this is a no-op. The server does not echo a client-initiated close packet, so the local window state is cleared after a successful packet write.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "pickup_inventory_slot",
                "description": "Use Vanilla's normal left/right button pickup on one visible slot in the active ScreenHandler. Button 0 moves/picks up a whole stack; button 1 picks up or places one item. This supports ordinary crafting-grid and container slot operations. Negative/outside-window slots are rejected, so it cannot drop the cursor stack outside the menu. The result is only a packet-write receipt; use inventory_status for server-authoritative reconciliation.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "slot": { "type": "integer", "minimum": 0, "maximum": 32767 },
                        "button": { "type": "integer", "enum": [0, 1] }
                    },
                    "required": ["slot", "button"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "quick_move_inventory_slot",
                "description": "Use the active vanilla ScreenHandler quick-move rule for a visible slot. Requires the corresponding container to be open.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "source_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 }
                    },
                    "required": ["source_slot"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "move_inventory_to_hotbar",
                "description": "Move a visible container stack into an empty hotbar slot without replacing an occupied slot.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "source_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 },
                        "slot": { "type": "integer", "minimum": 0, "maximum": 8 }
                    },
                    "required": ["source_slot", "slot"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "swap_inventory_with_hotbar",
                "description": "Swap a visible container slot with a selected hotbar slot. This can exchange two occupied stacks; use move_inventory_to_hotbar when the target must remain empty.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "source_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 },
                        "slot": { "type": "integer", "minimum": 0, "maximum": 8 }
                    },
                    "required": ["source_slot", "slot"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "drop_one_inventory_item",
                "description": "Drop exactly one item from a visible slot.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "source_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 }
                    },
                    "required": ["source_slot"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "drop_inventory_stack",
                "description": "Drop the entire stack from a visible slot. Requires confirm=true to make the destructive scope explicit.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "source_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 },
                        "confirm": { "type": "boolean", "const": true }
                    },
                    "required": ["source_slot", "confirm"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "craft_item",
                "description": "Craft an item using the always-available player 2x2 grid when the recipe fits, or the currently open vanilla crafting table for larger recipes. Uses the server-synchronized recipe snapshot. Supply the result item name (for example minecraft:oak_planks), how many result items are wanted, and optionally a recipe id when several recipes produce that item. The call validates the plan against the live grid and visible player inventory, then returns accepted; keep calling tick() and next_update() until the crafting field reports done or failed. The terminal done/failed status remains visible until another craft request starts. One Click Container is sent per tick so the server stays authoritative. Spectator and unknown game modes, a non-empty cursor, an occupied grid the plan does not expect, navigation or mining tasks, and an unsynchronized inventory or closed crafting table are rejected instead of guessed.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "item": { "type": "string", "description": "Result item name, for example minecraft:oak_planks." },
                        "count": { "type": "integer", "minimum": 1, "maximum": 1024 },
                        "recipe": { "type": "string", "description": "Optional recipe id when several recipes produce the item." }
                    },
                    "required": ["item", "count"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "collect_matching_items",
                "description": "Use vanilla PICKUP_ALL to collect matching stacks into a non-empty cursor stack; the anchor slot must be empty.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "empty_anchor_slot": { "type": "integer", "minimum": -32768, "maximum": 32767 }
                    },
                    "required": ["empty_anchor_slot"],
                    "additionalProperties": false
                }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use mcagent_core::player::interaction::{BlockPos, Face, MiningMode};
    use mcagent_core::player::inventory::ItemStack;
    use mcagent_core::player::state::GameMode;
    use mcagent_nav::GridWorld;
    use mcagent_nav::astar::Node;

    use super::{
        AgentError, ChatPacket, Column, ColumnKind, adjacent_block, block_interaction_reach,
        column_kind_index, entity_interaction_origin_distance, face_name, floor_to_i32, hand_name,
        horizontal_distance, is_hostile_entity_name, item_stack_json, mining_interaction_reach,
        mining_target_distance, next_chat_timestamp_and_salt, optional_observe_entities_radius,
        optional_survey_radius, parse_block_search_query, parse_face, parse_hand,
        placement_hit_distance, player_entity_interaction_range, player_eye_height,
        prepare_chat_packet, required_bool_argument, required_confirmation, required_crafter_slot,
        required_f32, required_hotbar_slot, required_i16, required_i32,
        required_inventory_pickup_button, required_inventory_pickup_slot, required_route_waypoints,
        scan_named_blocks, terrain_column_json, tool_definitions, unsigned_chat_message_payload,
        validate_entity_interaction_hit, validate_placement_hit, vanilla_block_state_range,
        vanilla_look_angles, vanilla_outline_held_item_id, vanilla_rotation_vector,
        vanilla_single_state_block_state, world_bearing,
    };
    #[test]
    fn send_chat_routes_plain_text_and_slash_commands_to_distinct_packets() {
        assert_eq!(
            prepare_chat_packet("hello there").unwrap(),
            ChatPacket::Message("hello there".to_owned())
        );
        assert_eq!(
            prepare_chat_packet("/reg synthetic synthetic").unwrap(),
            ChatPacket::Command("reg synthetic synthetic".to_owned())
        );
        assert_eq!(
            prepare_chat_packet("///help").unwrap(),
            ChatPacket::Command("help".to_owned())
        );
    }

    #[test]
    fn send_chat_rejects_empty_messages_and_slash_only_commands() {
        for input in ["", "   ", "\t\n", "/", "///"] {
            assert!(
                matches!(
                    prepare_chat_packet(input),
                    Err(AgentError::InvalidStringArgument("message"))
                ),
                "input should be rejected: {input:?}"
            );
        }
    }

    #[test]
    fn send_chat_limits_payloads_to_256_unicode_characters() {
        let text = "猫".repeat(300);
        let ChatPacket::Message(bounded) = prepare_chat_packet(&text).unwrap() else {
            panic!("plain text must remain a chat_message");
        };
        assert_eq!(bounded.chars().count(), 256);

        let command = format!("/{}", "界".repeat(300));
        let ChatPacket::Command(bounded_command) = prepare_chat_packet(&command).unwrap() else {
            panic!("slash-prefixed text must remain a chat_command");
        };
        assert_eq!(bounded_command.chars().count(), 256);
    }

    #[test]
    fn unsigned_chat_payload_matches_vanilla_1_21_1_fields() {
        assert_eq!(
            unsigned_chat_message_payload("hello", 1234, 5678),
            json!({
                "message": "hello",
                "timestamp": 1234,
                "salt": 5678,
                "signature": null,
                "offset": 0,
                "acknowledged": [0, 0, 0]
            })
        );
    }

    #[test]
    fn chat_timestamps_are_nonnegative_and_salts_are_unique_in_process() {
        let mut previous = None;
        for _ in 0..100 {
            let (timestamp, salt) = next_chat_timestamp_and_salt();
            assert!(timestamp >= 0);
            if let Some(previous) = previous {
                assert!(salt > previous, "chat salts must increase monotonically");
            }
            previous = Some(salt);
        }
    }

    #[test]
    fn route_waypoints_are_parsed_strictly_and_in_order() {
        let arguments = json!({
            "waypoints": [
                { "x": 0, "y": -42, "z": 0 },
                { "x": 0, "y": -42, "z": 3 },
                { "x": 2, "y": -41, "z": 10 }
            ]
        });
        let waypoints = required_route_waypoints(&arguments).expect("ordered route parses");
        assert_eq!(
            waypoints,
            vec![
                Node::new(0, -42, 0),
                Node::new(0, -42, 3),
                Node::new(2, -41, 10)
            ]
        );

        // A route that silently drops a leg is worse than one that refuses to
        // start: the bot would then run a course nobody asked for.
        let misspelled = json!({ "waypoints": [{ "x": 0, "y": -42, "w": 3 }] });
        assert!(matches!(
            required_route_waypoints(&misspelled),
            Err(AgentError::InvalidRouteWaypoints { .. })
        ));
        let empty = json!({ "waypoints": [] });
        assert!(matches!(
            required_route_waypoints(&empty),
            Err(AgentError::InvalidRouteWaypoints { .. })
        ));
        let not_an_array = json!({ "waypoints": { "x": 0, "y": -42, "z": 0 } });
        assert!(matches!(
            required_route_waypoints(&not_an_array),
            Err(AgentError::InvalidRouteWaypoints { .. })
        ));
    }

    #[test]
    fn course_leg_length_is_optional_and_bounded() {
        assert_eq!(super::optional_course_leg(&json!({})).unwrap(), None);
        assert_eq!(
            super::optional_course_leg(&json!({ "leg_blocks": 4 })).unwrap(),
            Some(4)
        );
        // Out-of-range and non-integer values are refused, not clamped: silently
        // turning a 40-block leg into 8 would walk a different course.
        assert!(matches!(
            super::optional_course_leg(&json!({ "leg_blocks": 0 })),
            Err(AgentError::InvalidCourseLeg(0))
        ));
        assert!(matches!(
            super::optional_course_leg(&json!({ "leg_blocks": 9 })),
            Err(AgentError::InvalidCourseLeg(9))
        ));
        assert!(matches!(
            super::optional_course_leg(&json!({ "leg_blocks": "4" })),
            Err(AgentError::InvalidCourseLeg(0))
        ));
    }

    #[test]
    fn preview_route_tool_schema_is_closed_and_bounded() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "preview_route")
            .expect("sequential read-only route preview tool exists");
        let parameters = &tool["function"]["parameters"];
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(parameters["required"], json!(["waypoints"]));
        assert_eq!(parameters["properties"]["waypoints"]["minItems"], 1);
        assert_eq!(
            parameters["properties"]["waypoints"]["maxItems"],
            super::MAX_ROUTE_WAYPOINTS as u64
        );
        assert_eq!(parameters["properties"]["budget_ms"]["minimum"], 250);
        assert_eq!(parameters["properties"]["budget_ms"]["maximum"], 3_000);
    }

    #[test]
    fn preview_navigation_tool_schema_is_read_only_and_budget_bounded() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "preview_navigation")
            .expect("read-only navigation preview tool exists");
        let parameters = &tool["function"]["parameters"];
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(parameters["required"], json!(["x", "y", "z"]));
        let budget = &parameters["properties"]["budget_ms"];
        assert_eq!(budget["type"], "integer");
        assert_eq!(budget["minimum"], 250);
        assert_eq!(budget["maximum"], 3_000);
        assert_eq!(budget["default"], 1_500);
        assert!(
            tool["function"]["description"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("read-only")
        );
    }

    #[test]
    fn navigate_route_tool_schema_is_closed_and_bounded() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "navigate_route")
            .expect("route tool exists");
        let parameters = &tool["function"]["parameters"];
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(parameters["required"], json!(["waypoints"]));
        let waypoints = &parameters["properties"]["waypoints"];
        assert_eq!(waypoints["minItems"], 1);
        assert_eq!(waypoints["maxItems"], super::MAX_ROUTE_WAYPOINTS as u64);
        assert_eq!(waypoints["items"]["additionalProperties"], false);
        assert_eq!(waypoints["items"]["required"], json!(["x", "y", "z"]));
    }

    #[test]
    fn navigate_course_tool_schema_is_closed_and_bounded() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "navigate_course")
            .expect("course tool exists");
        let parameters = &tool["function"]["parameters"];
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(parameters["required"], json!(["x", "y", "z"]));
        let leg = &parameters["properties"]["leg_blocks"];
        assert_eq!(leg["minimum"], 1);
        assert_eq!(leg["maximum"], 8);
        assert_eq!(leg["default"], super::DEFAULT_COURSE_LEG as u64);
    }

    #[test]
    fn course_progress_ignores_height_but_sees_horizontal_orbits() {
        // Climbing a staircase increases vertical distance while closing on the
        // goal horizontally; that must count as progress, not as a stall.
        let low = Node::new(0, 64, 0);
        let high = Node::new(3, 68, 0);
        let goal = Node::new(10, 80, 0);
        assert!(horizontal_distance(high, goal) < horizontal_distance(low, goal));

        // A leg that stays the same horizontal distance is an orbit: the caller
        // must be able to tell that apart from a detour that does close in.
        let detour = Node::new(0, 64, 4);
        assert!(horizontal_distance(detour, goal) > horizontal_distance(low, goal));
        assert_eq!(horizontal_distance(low, low), 0.0);
    }

    #[test]
    fn entity_bearing_matches_world_axes() {
        assert_eq!(world_bearing(0.0, -3.0), "north");
        assert_eq!(world_bearing(0.0, 3.0), "south");
        assert_eq!(world_bearing(-3.0, 0.0), "west");
        assert_eq!(world_bearing(3.0, 0.0), "east");
        // Diagonals resolve on the dominant axis.
        assert_eq!(world_bearing(5.0, -2.0), "east");
        assert_eq!(world_bearing(-2.0, 8.0), "south");
    }

    #[test]
    fn hostile_hint_uses_registry_keys_only() {
        assert!(is_hostile_entity_name("minecraft:creeper"));
        assert!(is_hostile_entity_name("minecraft:enderman"));
        assert!(is_hostile_entity_name("minecraft:ender_dragon"));
        assert!(!is_hostile_entity_name("minecraft:cow"));
        assert!(!is_hostile_entity_name("minecraft:player"));
        assert!(!is_hostile_entity_name("creeper"));
    }

    #[test]
    fn observe_entities_radius_bounds_and_default() {
        assert_eq!(optional_observe_entities_radius(&json!({})).unwrap(), 32.0);
        assert_eq!(
            optional_observe_entities_radius(&json!({ "radius": 12.5 })).unwrap(),
            12.5
        );
        assert_eq!(
            optional_observe_entities_radius(&json!({ "radius": 128 })).unwrap(),
            128.0
        );
        assert!(optional_observe_entities_radius(&json!({ "radius": -1 })).is_err());
        assert!(optional_observe_entities_radius(&json!({ "radius": 129 })).is_err());
        assert!(optional_observe_entities_radius(&json!({ "radius": "x" })).is_err());
    }

    #[test]
    fn close_container_tool_schema_is_empty_and_closed() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "close_container")
            .expect("close container tool exists");
        assert_eq!(tool["function"]["parameters"]["properties"], json!({}));
        assert_eq!(
            tool["function"]["parameters"]["additionalProperties"],
            false
        );
    }

    #[test]
    fn player_movement_state_tool_schema_requires_both_flags_and_is_closed() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "set_player_movement_state")
            .expect("player movement state tool exists");
        let function = &tool["function"];
        assert_eq!(
            function["parameters"]["required"],
            json!(["sprinting", "sneaking"])
        );
        assert_eq!(
            function["parameters"]["properties"]["sprinting"]["type"],
            "boolean"
        );
        assert_eq!(
            function["parameters"]["properties"]["sneaking"]["type"],
            "boolean"
        );
        assert_eq!(function["parameters"]["additionalProperties"], false);
    }

    #[test]
    fn pickup_inventory_tool_schema_is_closed_and_limits_buttons_and_slots() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "pickup_inventory_slot")
            .expect("inventory pickup tool exists");
        let function = &tool["function"];
        assert_eq!(
            function["parameters"]["required"],
            json!(["slot", "button"])
        );
        assert_eq!(function["parameters"]["properties"]["slot"]["minimum"], 0);
        assert_eq!(
            function["parameters"]["properties"]["slot"]["maximum"],
            32767
        );
        assert_eq!(
            function["parameters"]["properties"]["button"]["enum"],
            json!([0, 1])
        );
        assert_eq!(function["parameters"]["additionalProperties"], false);
    }

    #[test]
    fn pickup_inventory_arguments_reject_outside_window_slots_and_other_buttons() {
        assert_eq!(
            required_inventory_pickup_slot(&json!({"slot": 0})).unwrap(),
            0
        );
        assert_eq!(
            required_inventory_pickup_slot(&json!({"slot": 32767})).unwrap(),
            32767
        );
        assert!(matches!(
            required_inventory_pickup_slot(&json!({"slot": -1})),
            Err(AgentError::InvalidInventoryPickupSlot(-1))
        ));
        assert_eq!(
            required_inventory_pickup_button(&json!({"button": 0})).unwrap(),
            0
        );
        assert_eq!(
            required_inventory_pickup_button(&json!({"button": 1})).unwrap(),
            1
        );
        assert!(matches!(
            required_inventory_pickup_button(&json!({"button": 2})),
            Err(AgentError::InvalidInventoryPickupButton(2))
        ));
        assert!(matches!(
            required_inventory_pickup_button(&json!({"button": "left"})),
            Err(AgentError::InvalidIntegerArgument("button"))
        ));
    }

    #[test]
    fn crafter_tool_schemas_are_closed_and_bounded() {
        let definitions = tool_definitions();
        let status = definitions
            .iter()
            .find(|tool| tool["function"]["name"] == "crafter_status")
            .expect("Crafter status tool exists");
        assert_eq!(status["function"]["parameters"]["properties"], json!({}));
        assert_eq!(
            status["function"]["parameters"]["additionalProperties"],
            false
        );

        let toggle = definitions
            .iter()
            .find(|tool| tool["function"]["name"] == "set_crafter_slot_enabled")
            .expect("Crafter slot toggle tool exists");
        assert_eq!(
            toggle["function"]["parameters"]["required"],
            json!(["slot", "enabled"])
        );
        assert_eq!(
            toggle["function"]["parameters"]["properties"]["slot"]["minimum"],
            0
        );
        assert_eq!(
            toggle["function"]["parameters"]["properties"]["slot"]["maximum"],
            8
        );
        assert_eq!(
            toggle["function"]["parameters"]["properties"]["enabled"]["type"],
            "boolean"
        );
        assert_eq!(
            toggle["function"]["parameters"]["additionalProperties"],
            false
        );
    }

    #[test]
    fn crafter_tool_arguments_reject_missing_or_wrong_boolean_and_invalid_slots() {
        assert!(required_bool_argument(&json!({"enabled": true}), "enabled").unwrap());
        assert!(matches!(
            required_bool_argument(&json!({"enabled": "true"}), "enabled"),
            Err(AgentError::InvalidBooleanArgument("enabled"))
        ));
        assert!(required_crafter_slot(&json!({"slot": 0})).is_ok());
        assert!(required_crafter_slot(&json!({"slot": 8})).is_ok());
        assert!(required_crafter_slot(&json!({"slot": -1})).is_err());
        assert!(required_crafter_slot(&json!({"slot": 9})).is_err());
    }

    #[test]
    fn survey_radius_defaults_and_enforces_the_bounded_integer_range() {
        assert_eq!(optional_survey_radius(&json!({})).unwrap(), 3);
        assert_eq!(optional_survey_radius(&json!({ "radius": 0 })).unwrap(), 0);
        assert_eq!(optional_survey_radius(&json!({ "radius": 8 })).unwrap(), 8);
        assert!(matches!(
            optional_survey_radius(&json!({ "radius": -1 })),
            Err(AgentError::InvalidSurveyRadius(-1))
        ));
        assert!(matches!(
            optional_survey_radius(&json!({ "radius": 9 })),
            Err(AgentError::InvalidSurveyRadius(9))
        ));
        assert!(matches!(
            optional_survey_radius(&json!({ "radius": 1.5 })),
            Err(AgentError::InvalidIntegerArgument("radius"))
        ));
    }

    #[test]
    fn terrain_column_serialization_preserves_unknowns_and_real_shape_facts() {
        let unknown = Column {
            dx: 1,
            dz: -2,
            x: 11,
            z: -12,
            kind: ColumnKind::Unknown,
            climbable: false,
            surface: None,
            surface_kind: None,
            standable: false,
            drop: None,
        };
        let encoded = terrain_column_json(unknown);
        assert_eq!(encoded["kind"], "unknown");
        assert_eq!(encoded["climbable"], false);
        assert_eq!(encoded["surface_y"], Value::Null);
        assert_eq!(encoded["surface_kind"], Value::Null);
        assert_eq!(encoded["standable"], false);
        assert_eq!(encoded["drop"], Value::Null);
        assert_eq!(encoded["is_pit"], false);

        let pit = Column {
            dx: 0,
            dz: 1,
            x: 10,
            z: -9,
            kind: ColumnKind::Lava,
            climbable: false,
            surface: Some(-2.0),
            surface_kind: Some(ColumnKind::Lava),
            standable: false,
            drop: Some(2.0),
        };
        let encoded = terrain_column_json(pit);
        assert_eq!(encoded["kind"], "lava");
        assert_eq!(encoded["climbable"], false);
        assert_eq!(encoded["surface_y"], -2.0);
        assert_eq!(encoded["surface_kind"], "lava");
        assert_eq!(encoded["standable"], false);
        assert_eq!(encoded["is_pit"], true);
        assert_eq!(column_kind_index(ColumnKind::Hazard), 5);
    }

    #[test]
    fn craft_item_tool_schema_requires_item_and_count_and_is_closed() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "craft_item")
            .expect("craft item tool exists");
        let parameters = &tool["function"]["parameters"];
        assert_eq!(parameters["required"], json!(["item", "count"]));
        assert_eq!(parameters["properties"]["count"]["minimum"], 1);
        assert_eq!(parameters["properties"]["count"]["maximum"], 1024);
        assert_eq!(parameters["additionalProperties"], false);
    }

    #[test]
    fn tool_descriptors_are_unique_and_have_closed_object_schemas() {
        let definitions = tool_definitions();
        let names = definitions
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(definitions.len(), 37);
        assert_eq!(names.len(), definitions.len());
        for tool in definitions {
            assert_eq!(tool["type"], "function");
            assert_eq!(tool["function"]["parameters"]["type"], "object");
            assert_eq!(
                tool["function"]["parameters"]["additionalProperties"],
                false
            );
        }
    }

    #[test]
    fn swap_offhand_tool_schema_is_empty_and_closed() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "swap_offhand")
            .expect("offhand swap tool exists");
        assert_eq!(tool["function"]["parameters"]["properties"], json!({}));
        assert_eq!(
            tool["function"]["parameters"]["additionalProperties"],
            false
        );
        assert!(
            tool["function"]["description"]
                .as_str()
                .unwrap()
                .contains("SWAP_ITEM_WITH_OFFHAND")
        );
    }

    #[test]
    fn entity_interaction_distance_uses_full_three_dimensional_eye_to_origin_distance() {
        let distance =
            entity_interaction_origin_distance([0.5, 65.62, 0.5], [0.5, 64.0, 2.5]).unwrap();
        assert!((distance - (1.62_f64 * 1.62 + 2.0 * 2.0).sqrt()).abs() < 1.0e-9);
    }

    #[test]
    fn entity_interaction_distance_rejects_non_finite_positions() {
        assert!(matches!(
            entity_interaction_origin_distance([f64::NAN, 0.0, 0.0], [0.0; 3]),
            Err(AgentError::InvalidLookCoordinates)
        ));
        assert!(matches!(
            entity_interaction_origin_distance([0.0; 3], [0.0, f64::INFINITY, 0.0]),
            Err(AgentError::InvalidLookCoordinates)
        ));
    }

    #[test]
    fn entity_interaction_range_uses_synced_attribute_and_vanilla_default() {
        use mcagent_core::entity::{AttributeModifier, AttributeOperation, AttributeState};
        let mut attributes = std::collections::BTreeMap::new();

        assert_eq!(player_entity_interaction_range(&attributes).unwrap(), 3.0);

        // The pinned 1.21.1 attributes.json places player.entity_interaction_range at ID 9.
        attributes.insert(
            9,
            AttributeState {
                base: 4.0,
                modifiers: vec![AttributeModifier {
                    id: "test".to_owned(),
                    amount: 0.5,
                    operation: AttributeOperation::AddMultipliedTotal,
                }],
            },
        );
        assert_eq!(player_entity_interaction_range(&attributes).unwrap(), 6.0);

        attributes.insert(
            9,
            AttributeState {
                base: f64::NAN,
                modifiers: Vec::new(),
            },
        );
        assert!(matches!(
            player_entity_interaction_range(&attributes),
            Err(AgentError::InvalidEntityInteractionRange)
        ));
    }

    #[test]
    fn entity_interaction_tool_schema_is_closed_and_non_attack_only() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "interact_entity")
            .expect("entity interaction tool exists");
        let function = &tool["function"];
        assert_eq!(function["parameters"]["additionalProperties"], false);
        assert_eq!(
            function["parameters"]["required"],
            json!(["entity_id", "hand"])
        );
        assert_eq!(
            function["parameters"]["properties"]["hand"]["enum"],
            json!(["main", "off"])
        );
        assert!(
            function["description"]
                .as_str()
                .unwrap()
                .contains("entity type names are optional")
        );
        assert!(
            !function["parameters"]["properties"]
                .as_object()
                .unwrap()
                .contains_key("mode")
        );
    }

    #[test]
    fn entity_interact_at_tool_schema_requires_relative_hit_and_is_closed() {
        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool["function"]["name"] == "interact_entity_at")
            .expect("entity interact-at tool exists");
        let function = &tool["function"];
        assert_eq!(function["parameters"]["additionalProperties"], false);
        assert_eq!(
            function["parameters"]["required"],
            json!([
                "entity_id",
                "hand",
                "relative_hit_x",
                "relative_hit_y",
                "relative_hit_z"
            ])
        );
        assert_eq!(
            function["parameters"]["properties"]["hand"]["enum"],
            json!(["main", "off"])
        );
        assert_eq!(
            function["parameters"]["properties"]
                .as_object()
                .unwrap()
                .len(),
            5
        );
        assert!(
            function["description"]
                .as_str()
                .unwrap()
                .contains("entity origin")
        );
    }

    #[test]
    fn entity_interact_at_rejects_non_finite_hit_offsets() {
        assert!(validate_entity_interaction_hit([0.0, 1.8, -0.25]).is_ok());
        assert!(matches!(
            validate_entity_interaction_hit([f32::NAN, 0.0, 0.0]),
            Err(AgentError::InvalidEntityInteractionHit)
        ));
        assert!(matches!(
            validate_entity_interaction_hit([0.0, f32::INFINITY, 0.0]),
            Err(AgentError::InvalidEntityInteractionHit)
        ));
    }

    #[test]
    fn named_block_ranges_come_from_the_pinned_vanilla_catalogue() {
        assert_eq!(vanilla_block_state_range("stone"), Some((1, 1)));
        assert_eq!(vanilla_block_state_range("chest"), Some((2_954, 2_977)));
        assert_eq!(vanilla_block_state_range("not_a_block"), None);
    }

    #[test]
    fn block_search_arguments_normalize_names_and_enforce_bounds() {
        let query = parse_block_search_query(&json!({
            "blocks": ["chest", "minecraft:chest", "stone"],
            "radius": 12,
            "y_min_offset": -8,
            "y_max_offset": 8,
            "limit": 64
        }))
        .unwrap();
        assert_eq!(query.targets.len(), 2, "qualified aliases are deduplicated");
        assert_eq!(query.targets[0].name, "minecraft:chest");
        assert_eq!(query.radius, 12);
        assert_eq!(query.limit, 64);

        assert!(matches!(
            parse_block_search_query(&json!({ "blocks": [] })),
            Err(AgentError::InvalidBlockNames)
        ));
        assert!(matches!(
            parse_block_search_query(&json!({ "blocks": ["not_a_vanilla_block"] })),
            Err(AgentError::UnknownVanillaBlockName(_))
        ));
        assert!(matches!(
            parse_block_search_query(&json!({ "blocks": ["stone"], "radius": 13 })),
            Err(AgentError::InvalidBlockSearchRadius(13))
        ));
        assert!(matches!(
            parse_block_search_query(&json!({
                "blocks": ["stone"],
                "y_min_offset": -9,
                "y_max_offset": 8
            })),
            Err(AgentError::InvalidBlockSearchVerticalRange)
        ));
        assert!(matches!(
            parse_block_search_query(&json!({ "blocks": ["stone"], "limit": 65 })),
            Err(AgentError::InvalidBlockSearchLimit(65))
        ));
    }

    #[test]
    fn named_block_scan_is_bounded_nearest_first_and_skips_unloaded_cells() {
        let (chest_min, chest_max) = vanilla_block_state_range("chest").unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(1, 64, 0, chest_min);
        world.set(3, 64, 0, chest_max);
        world.set(2, 64, 0, chest_min);
        world.mark_unloaded(2, 64, 0);
        world.set(13, 64, 0, chest_min);

        let query = parse_block_search_query(&json!({
            "blocks": ["minecraft:chest"],
            "radius": 3,
            "y_min_offset": 0,
            "y_max_offset": 0,
            "limit": 1
        }))
        .unwrap();
        let result = scan_named_blocks(&world, [0.5, 64.0, 0.5], &query).unwrap();

        assert_eq!(result["scanned_cells"], 49);
        assert_eq!(result["known_cells"], 48);
        assert_eq!(result["unknown_cells"], 1);
        assert_eq!(result["complete"], false);
        assert_eq!(
            result["matches_total"], 2,
            "unloaded and out-of-bounds cells are skipped"
        );
        assert_eq!(result["returned"], 1);
        assert_eq!(result["truncated"], true);
        assert_eq!(result["blocks"][0]["name"], "minecraft:chest");
        assert_eq!(result["blocks"][0]["position"]["x"], 1);
        assert_eq!(result["blocks"][0]["state_id"], chest_min);
    }

    #[test]
    fn named_block_scan_rejects_vertical_coordinate_overflow() {
        let query = parse_block_search_query(&json!({
            "blocks": ["stone"],
            "y_min_offset": 0,
            "y_max_offset": 8
        }))
        .unwrap();
        let world = GridWorld::new(-64, 384);
        assert!(matches!(
            scan_named_blocks(&world, [0.5, f64::from(i32::MAX), 0.5], &query),
            Err(AgentError::BlockSearchCoordinateOverflow)
        ));
    }

    #[test]
    fn player_eye_height_matches_vanilla_pose_dimensions() {
        assert_eq!(player_eye_height(0), Some(1.62));
        assert_eq!(player_eye_height(1), Some(0.4));
        assert_eq!(player_eye_height(2), Some(0.2));
        assert_eq!(player_eye_height(3), Some(0.4));
        assert_eq!(player_eye_height(4), Some(0.4));
        assert_eq!(player_eye_height(5), Some(1.27));
        assert_eq!(player_eye_height(6), Some(1.62));
        assert_eq!(player_eye_height(17), Some(1.62));
        assert_eq!(player_eye_height(18), None);
        assert_eq!(player_eye_height(-1), None);
    }

    #[test]
    fn vanilla_look_angles_match_cardinal_directions_and_pitch_sign() {
        let eye = [0.5, 65.62, 0.5];
        let cases = [
            ([0.5, 65.62, 2.5], 0.0, 0.0),
            ([2.5, 65.62, 0.5], -90.0, 0.0),
            ([-1.5, 65.62, 0.5], 90.0, 0.0),
            ([0.5, 65.62, -1.5], -180.0, 0.0),
            ([0.5, 67.62, 2.5], 0.0, -45.0),
            ([0.5, 63.62, 2.5], 0.0, 45.0),
        ];
        for (target, expected_yaw, expected_pitch) in cases {
            let (yaw, pitch, distance) = vanilla_look_angles(eye, target, 37.0).unwrap();
            assert!((yaw - expected_yaw).abs() < 1.0e-5, "yaw {yaw}");
            assert!((pitch - expected_pitch).abs() < 1.0e-5, "pitch {pitch}");
            assert!(distance.is_finite() && distance > 0.0);
        }
    }

    #[test]
    fn raycast_held_item_context_uses_server_registry_names_not_network_ids() {
        use mcagent_core::world::registry::RegistryStore;

        let mut registries = RegistryStore::new();
        registries
            .apply_registry_data(&json!({
                "id": "minecraft:item",
                "entries": [
                    { "key": "modded:custom_item", "value": null },
                    { "key": "minecraft:light", "value": null }
                ]
            }))
            .unwrap();

        assert_eq!(
            vanilla_outline_held_item_id(&ItemStack::new(0, 1, 64), &registries).unwrap(),
            None,
            "a modded item cannot satisfy a vanilla held-item identity check"
        );
        assert_eq!(
            vanilla_outline_held_item_id(&ItemStack::new(1, 1, 64), &registries).unwrap(),
            Some(444),
            "server ID 1 resolves by registry key to vanilla light ID 444"
        );
        assert_eq!(
            vanilla_outline_held_item_id(&ItemStack::empty(), &registries).unwrap(),
            None
        );
        assert!(matches!(
            vanilla_outline_held_item_id(&ItemStack::new(99, 1, 64), &registries),
            Err(AgentError::RaycastInventoryUnavailable(_))
        ));
    }

    #[test]
    fn vanilla_rotation_vector_matches_yaw_pitch_axes_and_is_unit_length() {
        let cases = [
            (0.0, 0.0, [0.0, 0.0, 1.0]),
            (90.0, 0.0, [-1.0, 0.0, 0.0]),
            (-90.0, 0.0, [1.0, 0.0, 0.0]),
            (0.0, 30.0, [0.0, -0.5, 3.0_f64.sqrt() / 2.0]),
            (0.0, -30.0, [0.0, 0.5, 3.0_f64.sqrt() / 2.0]),
        ];
        for (yaw, pitch, expected) in cases {
            let actual = vanilla_rotation_vector(yaw, pitch).unwrap();
            for axis in 0..3 {
                assert!(
                    (actual[axis] - expected[axis]).abs() < 1.0e-9,
                    "axis {axis}: {actual:?} != {expected:?}"
                );
            }
            let length = actual[0].hypot(actual[1]).hypot(actual[2]);
            assert!((length - 1.0).abs() < 1.0e-9);
        }
    }

    #[test]
    fn vanilla_rotation_vector_rejects_non_finite_angles() {
        assert!(matches!(
            vanilla_rotation_vector(f32::NAN, 0.0),
            Err(AgentError::InvalidLookCoordinates)
        ));
        assert!(matches!(
            vanilla_rotation_vector(0.0, f32::INFINITY),
            Err(AgentError::InvalidLookCoordinates)
        ));
    }

    #[test]
    fn vertical_look_preserves_yaw_and_coincident_points_are_rejected() {
        let (yaw, pitch, _) =
            vanilla_look_angles([1.0, 64.0, 2.0], [1.0, 65.0, 2.0], 725.0).unwrap();
        assert!((yaw - 5.0).abs() < 1.0e-5, "wrapped yaw {yaw}");
        assert_eq!(pitch, -90.0);
        assert!(matches!(
            vanilla_look_angles([1.0, 64.0, 2.0], [1.0, 64.0, 2.0], 0.0),
            Err(AgentError::LookTargetCoincident)
        ));
        assert!(matches!(
            vanilla_look_angles([f64::NAN, 0.0, 0.0], [1.0, 2.0, 3.0], 0.0),
            Err(AgentError::InvalidLookCoordinates)
        ));
    }

    #[test]
    fn simple_vanilla_block_items_resolve_to_one_known_state() {
        assert_eq!(vanilla_single_state_block_state("stone"), Some(1));
        assert_eq!(vanilla_single_state_block_state("oak_planks"), Some(15));
        assert_eq!(vanilla_single_state_block_state("oak_stairs"), None);
        assert_eq!(vanilla_single_state_block_state("oak_slab"), None);
        assert_eq!(vanilla_single_state_block_state("not_a_block"), None);
    }

    #[test]
    fn face_adjacent_placement_coordinates_do_not_overflow() {
        assert_eq!(
            adjacent_block(BlockPos::new(2, 3, 4), Face::Up).unwrap(),
            BlockPos::new(2, 4, 4)
        );
        assert_eq!(
            adjacent_block(BlockPos::new(2, 3, 4), Face::West).unwrap(),
            BlockPos::new(1, 3, 4)
        );
        assert!(matches!(
            adjacent_block(BlockPos::new(i32::MAX, 0, 0), Face::East),
            Err(AgentError::PlacementCoordinateOverflow)
        ));
    }

    #[test]
    fn placement_cursor_must_lie_on_the_requested_face() {
        assert!(validate_placement_hit(Face::Up, [0.25, 1.0, 0.75]).is_ok());
        assert!(validate_placement_hit(Face::North, [0.25, 0.5, 0.0]).is_ok());
        assert!(validate_placement_hit(Face::East, [1.0, 0.5, 0.75]).is_ok());
        assert!(matches!(
            validate_placement_hit(Face::Up, [0.25, 0.5, 0.75]),
            Err(AgentError::InvalidPlacementHit)
        ));
        assert!(matches!(
            validate_placement_hit(Face::South, [0.5, 0.5, 1.1]),
            Err(AgentError::InvalidPlacementHit)
        ));
        assert!(matches!(
            validate_placement_hit(Face::West, [f64::NAN, 0.5, 0.5]),
            Err(AgentError::InvalidPlacementHit)
        ));
    }

    #[test]
    fn placement_range_is_measured_to_the_actual_face_hit_not_block_centre() {
        let hit = [0.5, 1.0, 0.5];
        let near =
            placement_hit_distance(0.5, 64.0, 0.5, false, BlockPos::new(0, 64, 0), hit).unwrap();
        let far = placement_hit_distance(
            0.5,
            64.0,
            0.5,
            false,
            BlockPos::new(0, 64, 0),
            [0.5, 0.0, 1.0],
        )
        .unwrap();
        assert!((near - 0.62).abs() < 1.0e-9);
        assert!(far > near);
    }

    #[test]
    fn placement_number_arguments_reject_strings_and_float_overflow() {
        assert_eq!(
            required_f32(&json!({ "value": 0.25 }), "value").unwrap(),
            0.25
        );
        assert!(matches!(
            required_f32(&json!({ "value": "0.25" }), "value"),
            Err(AgentError::InvalidNumberArgument("value"))
        ));
        assert!(matches!(
            required_f32(&json!({ "value": 1.0e300 }), "value"),
            Err(AgentError::InvalidNumberArgument("value"))
        ));
    }

    #[test]
    fn hands_accept_only_main_or_off_and_round_trip_to_wire_names() {
        assert_eq!(hand_name(parse_hand(&json!("main")).unwrap()), "main");
        assert_eq!(hand_name(parse_hand(&json!("off")).unwrap()), "off");
        assert!(matches!(
            parse_hand(&json!("left")),
            Err(AgentError::InvalidStringArgument("hand"))
        ));
        assert!(matches!(
            parse_hand(&json!(0)),
            Err(AgentError::InvalidStringArgument("hand"))
        ));
    }

    #[test]
    fn block_interaction_reach_covers_vanilla_modes() {
        assert_eq!(block_interaction_reach(GameMode::Survival).unwrap(), 4.5);
        assert_eq!(block_interaction_reach(GameMode::Adventure).unwrap(), 4.5);
        assert_eq!(block_interaction_reach(GameMode::Spectator).unwrap(), 4.5);
        assert_eq!(block_interaction_reach(GameMode::Creative).unwrap(), 5.0);
        assert!(matches!(
            block_interaction_reach(GameMode::Unknown),
            Err(AgentError::GameModeUnavailable)
        ));
    }

    #[test]
    fn mining_face_arguments_accept_only_vanilla_faces() {
        assert_eq!(face_name(parse_face(&json!("up")).unwrap()), "up");
        assert_eq!(face_name(parse_face(&json!("north")).unwrap()), "north");
        assert!(matches!(
            parse_face(&json!("diagonal")),
            Err(AgentError::InvalidStringArgument("face"))
        ));
        assert!(matches!(
            parse_face(&json!(1)),
            Err(AgentError::InvalidStringArgument("face"))
        ));
    }

    #[test]
    fn mining_approach_candidates_are_standable_and_inside_interaction_reach() {
        use mcagent_nav::{BlockTable, Navigator};
        let table = BlockTable::builtin().expect("embedded block table compiles");
        let mut world = GridWorld::new(-64, 384);
        world.flat(0, 1);
        let target = BlockPos::new(6, 1, 0);
        let goals = super::mining_approach_goals(&world, &table, false, target, 4.5)
            .expect("loaded flat terrain has reachable mining positions");

        assert!(!goals.is_empty());
        let mut navigator = Navigator::new(&world, &table);
        for goal in &goals {
            assert!(
                navigator.is_standable(*goal),
                "candidate {goal:?} is not standable"
            );
            let feet = navigator
                .feet_position(*goal)
                .expect("standable candidates have a feet position");
            let distance =
                mining_target_distance(feet[0], feet[1], feet[2], false, target).unwrap();
            assert!(
                distance <= 4.35,
                "candidate {goal:?} exceeds the reach margin: {distance}"
            );
        }
        let mut sorted = goals.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(
            goals, sorted,
            "candidate positions are sorted and deduplicated"
        );
    }

    #[test]
    fn mining_approach_candidates_fail_closed_without_loaded_standable_terrain() {
        use mcagent_nav::BlockTable;
        let table = BlockTable::builtin().expect("embedded block table compiles");
        let mut world = GridWorld::new(-64, 384);
        world.flat(0, 1);
        let result =
            super::mining_approach_goals(&world, &table, false, BlockPos::new(0, 1_000, 0), 4.5);
        assert!(matches!(
            result,
            Err(AgentError::MiningApproachUnavailable(_))
        ));
    }

    #[test]
    fn mining_reach_uses_vanilla_mode_defaults_and_eye_position() {
        assert_eq!(mining_interaction_reach(MiningMode::Survival), 4.5);
        assert_eq!(mining_interaction_reach(MiningMode::Creative), 5.0);
        let standing =
            mining_target_distance(0.5, 64.0, 0.5, false, BlockPos::new(0, 64, 3)).unwrap();
        let sneaking =
            mining_target_distance(0.5, 64.0, 0.5, true, BlockPos::new(0, 64, 3)).unwrap();
        assert!(standing > sneaking);
        assert!((standing - (10.2544_f64).sqrt()).abs() < 1.0e-9);
    }

    #[test]
    fn floor_to_i32_rejects_non_finite_and_overflow_coordinates() {
        assert_eq!(floor_to_i32(-0.1).unwrap(), -1);
        assert!(matches!(
            floor_to_i32(f64::NAN),
            Err(AgentError::PlayerPositionUnavailable)
        ));
        assert!(matches!(
            floor_to_i32(f64::INFINITY),
            Err(AgentError::PlayerPositionUnavailable)
        ));
    }

    #[test]
    fn slot_arguments_enforce_signed_slot_and_hotbar_bounds() {
        assert_eq!(
            required_i16(&json!({ "slot": -999 }), "slot").unwrap(),
            -999
        );
        assert!(matches!(
            required_i16(&json!({ "slot": 32768 }), "slot"),
            Err(AgentError::InvalidIntegerArgument("slot"))
        ));
        assert!(matches!(
            required_i16(&json!({ "slot": 1.5 }), "slot"),
            Err(AgentError::InvalidIntegerArgument("slot"))
        ));
        assert_eq!(required_hotbar_slot(&json!({ "slot": 8 })).unwrap(), 8);
        assert!(matches!(
            required_hotbar_slot(&json!({ "slot": 9 })),
            Err(AgentError::InvalidHotbarSlot(9))
        ));
        assert!(matches!(
            required_hotbar_slot(&json!({ "slot": -1 })),
            Err(AgentError::InvalidHotbarSlot(-1))
        ));
    }

    #[test]
    fn item_names_are_resolved_from_the_server_registry_not_a_static_table() {
        use mcagent_core::{player::inventory::ItemStack, world::registry::RegistryStore};

        let mut registries = RegistryStore::new();
        registries
            .apply_registry_data(&json!({
                "id": "minecraft:item",
                "entries": [
                    { "key": "modded:custom_ore", "value": null },
                    { "key": "minecraft:stone", "value": null }
                ]
            }))
            .unwrap();

        let custom = item_stack_json(&ItemStack::new(0, 3, 64), &registries);
        assert_eq!(custom["item_name"], "modded:custom_ore");
        assert_eq!(custom["item_id"], 0);
        assert_eq!(custom["count"], 3);

        let unknown = item_stack_json(&ItemStack::new(99, 1, 64), &registries);
        assert_eq!(unknown["item_name"], Value::Null);
        assert_eq!(unknown["item_id"], 99);

        let empty = item_stack_json(&ItemStack::empty(), &registries);
        assert_eq!(empty["item_name"], Value::Null);
        assert_eq!(empty["item_id"], Value::Null);
    }

    #[test]
    fn dropping_a_full_stack_requires_explicit_confirmation() {
        assert!(!required_confirmation(&json!({ "confirm": false })));
        assert!(!required_confirmation(&json!({})));
        assert!(required_confirmation(&json!({ "confirm": true })));
    }

    #[test]
    fn integer_arguments_reject_fractional_and_out_of_range_values() {
        assert_eq!(required_i32(&json!({ "x": -12 }), "x").unwrap(), -12);
        assert!(matches!(
            required_i32(&json!({ "x": 1.5 }), "x"),
            Err(AgentError::InvalidIntegerArgument("x"))
        ));
        assert!(matches!(
            required_i32(&json!({ "x": 9_223_372_036_854_775_000_u64 }), "x"),
            Err(AgentError::InvalidIntegerArgument("x"))
        ));
    }
}

#[cfg(test)]
mod crafting_plan_tests {
    use serde_json::json;

    use mcagent_core::player::inventory::{ItemStack, vanilla_item_id};
    use mcagent_core::player::inventory_runtime::InventoryRuntime;
    use mcagent_core::recipe_runtime::RecipeRuntime;

    use super::{CraftingClick, CraftingTask, plan_crafting_click};

    fn plain(count: i32, item_id: i32) -> serde_json::Value {
        json!({ "itemCount": count, "itemId": item_id })
    }

    fn open_crafting_window(mut slots: Vec<serde_json::Value>) -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 7,
                    "inventoryType": 12,
                    "windowTitle": { "text": "Crafting" }
                }),
            )
            .unwrap();
        if slots.len() < 46 {
            slots.resize(46, json!({ "itemCount": 0 }));
        }
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 3,
                    "items": slots,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    fn planks_recipe() -> RecipeRuntime {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:oak_planks",
                    "type": "minecraft:crafting_shapeless",
                    "data": {
                        "group": "planks",
                        "category": 0,
                        "ingredients": [[plain(1, vanilla_item_id("oak_log").unwrap())]],
                        "result": plain(4, vanilla_item_id("oak_planks").unwrap())
                    }
                }]
            }))
            .unwrap();
        recipes
    }

    fn planks_task() -> CraftingTask {
        let mut cells = [None; 9];
        cells[0] = Some(vanilla_item_id("oak_log").unwrap());
        CraftingTask {
            recipe_id: "minecraft:oak_planks".to_owned(),
            result_item_id: vanilla_item_id("oak_planks").unwrap(),
            result_per_craft: 4,
            crafts_target: 2,
            baseline_inventory_count: 0,
            window_id: 7,
            cell_items: cells,
            clicks: 0,
            last_click_at: None,
        }
    }

    #[test]
    fn an_empty_grid_picks_up_an_ingredient_from_the_player_slots() {
        let log = vanilla_item_id("oak_log").unwrap();
        let mut slots = vec![plain(0, 0); 46];
        slots[37] = plain(3, log);
        let inventory = open_crafting_window(slots);
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        assert_eq!(click, CraftingClick::ClickSlot(37));
    }

    #[test]
    fn a_ready_grid_takes_the_result_without_a_shift_click() {
        let log = vanilla_item_id("oak_log").unwrap();
        let planks = vanilla_item_id("oak_planks").unwrap();
        let mut slots = vec![plain(0, 0); 46];
        slots[0] = plain(4, planks);
        slots[1] = plain(1, log);
        let inventory = open_crafting_window(slots);
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        assert_eq!(click, CraftingClick::CraftResult);
    }

    #[test]
    fn a_carried_ingredient_is_placed_into_the_planned_cell() {
        let log = vanilla_item_id("oak_log").unwrap();
        let mut inventory = open_crafting_window(vec![plain(0, 0); 46]);
        // Seed a cursor stack the way the server's Set Slot would.
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": plain(2, log)
                }),
            )
            .unwrap();
        assert_eq!(inventory.cursor().item_id, log);
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        assert_eq!(click, CraftingClick::PlaceCraftingItem(1));
    }

    #[test]
    fn a_carried_output_is_deposited_into_room_in_the_player_inventory() {
        let planks = vanilla_item_id("oak_planks").unwrap();
        let mut slots = vec![plain(0, 0); 46];
        slots[10] = plain(60, planks);
        let mut inventory = open_crafting_window(slots);
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": plain(4, planks)
                }),
            )
            .unwrap();
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        // 60 planks in slot 10 plus a carried 4 fits the 64 stack exactly, so
        // vanilla merges into that slot instead of opening a new one.
        assert_eq!(click, CraftingClick::ClickSlot(10));
    }

    #[test]
    fn a_full_inventory_fails_the_task_instead_of_dropping_items() {
        let planks = vanilla_item_id("oak_planks").unwrap();
        let mut slots = vec![plain(0, 0); 46];
        for slot in slots.iter_mut().skip(10) {
            *slot = plain(64, 1);
        }
        let mut inventory = open_crafting_window(slots);
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": plain(4, planks)
                }),
            )
            .unwrap();
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        assert_eq!(click, CraftingClick::Fail("output_inventory_full"));
    }

    #[test]
    fn an_unexpected_item_in_a_planned_cell_fails_closed() {
        let dirt = vanilla_item_id("dirt").unwrap();
        let mut slots = vec![plain(0, 0); 46];
        slots[1] = plain(1, dirt);
        let inventory = open_crafting_window(slots);
        let click = plan_crafting_click(&inventory, &planks_recipe(), &planks_task(), 2);
        assert_eq!(click, CraftingClick::Fail("unexpected_grid_item"));
    }

    #[test]
    fn a_recipe_with_no_matching_grid_item_never_invents_one() {
        let mut task = planks_task();
        task.cell_items[0] = Some(ItemStack::empty().item_id);
        let inventory = open_crafting_window(vec![plain(0, 0); 46]);
        let click = plan_crafting_click(&inventory, &planks_recipe(), &task, 2);
        assert!(matches!(click, CraftingClick::Fail(_)));
    }
}

#[cfg(test)]
mod respawn_timing_tests {
    use std::time::{Duration, Instant};

    use super::{RESPAWN_DELAY, respawn_request_due};

    #[test]
    fn a_living_or_unknown_player_never_requests_respawn() {
        let now = Instant::now();
        let armed = Some(now - RESPAWN_DELAY);
        assert!(!respawn_request_due(Some(20.0), armed, now));
        assert!(!respawn_request_due(Some(0.5), armed, now));
        assert!(!respawn_request_due(None, armed, now));
    }

    #[test]
    fn a_dead_player_waits_the_vanilla_death_screen_delay() {
        let now = Instant::now();
        assert!(!respawn_request_due(Some(0.0), None, now));
        let early = now - RESPAWN_DELAY + Duration::from_millis(1);
        assert!(!respawn_request_due(Some(0.0), Some(early), now));
        let due = now - RESPAWN_DELAY;
        assert!(respawn_request_due(Some(0.0), Some(due), now));
        let overdue = now - RESPAWN_DELAY - Duration::from_secs(1);
        assert!(respawn_request_due(Some(-1.0), Some(overdue), now));
    }
}
