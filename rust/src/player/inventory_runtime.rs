//! Server-authoritative inventory and open-window synchronization.
//!
//! Window 0 is the player's 46-slot inventory screen. Other windows include the
//! final 36 player slots (27 main-inventory slots, then 9 hotbar slots); updates
//! in that tail are mirrored into window 0 so observations stay consistent.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use serde_json::Value;
use thiserror::Error;

use crate::recipe_runtime::{CraftingTakeButton, CraftingTakeError, RecipeRuntime};

use super::inventory::{
    ChangedSlot, ClickPacket, ContainerState, InventoryError, ItemStack, SlotClickAction,
    vanilla_item_id,
};

const CARRIED_ITEM_SYNC_ID: i32 = -1;
const PLAYER_INVENTORY_SYNC_ID: i32 = -2;
const PLAYER_INVENTORY_SIZE: usize = 41;
const PLAYER_INVENTORY_SLOTS: usize = 46;
const PLAYER_TAIL_SLOTS: usize = 36;
const PLAYER_MAIN_SLOTS: usize = 27;
const PLAYER_MAIN_BASE: usize = 9;
const PLAYER_HOTBAR_BASE: usize = 36;
const MAX_PENDING_INVENTORY_ACTIONS: usize = 256;
const MAX_INVENTORY_ACTION_EVENTS: usize = 64;
const MAX_PENDING_DROP_PREDICTIONS: usize = 64;
const MAX_DROP_RECONCILIATION_EVENTS: usize = 64;
const MAX_ITEM_ENTITY_REMOVAL_EVENTS: usize = 256;
const INVENTORY_ACTION_TIMEOUT: Duration = Duration::from_secs(10);
const DROP_OBSERVATION_TIMEOUT: Duration = Duration::from_secs(10);
const DROP_OBSERVATION_RADIUS_SQUARED: f64 = 64.0;

fn vanilla_cartography_filled_map_item_id() -> i32 {
    static ITEM_ID: OnceLock<i32> = OnceLock::new();
    *ITEM_ID.get_or_init(|| {
        vanilla_item_id("filled_map").expect("Vanilla 1.21.1 item catalog must contain filled map")
    })
}

fn vanilla_cartography_material_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        let ids: HashSet<i32> = ["paper", "map", "glass_pane"]
            .iter()
            .map(|name| {
                vanilla_item_id(name)
                    .unwrap_or_else(|| panic!("missing Vanilla 1.21.1 cartography item {name}"))
            })
            .collect();
        assert_eq!(
            ids.len(),
            3,
            "Vanilla cartography material IDs must be unique"
        );
        ids
    })
}

const VANILLA_LOOM_BANNER_ITEM_NAMES: [&str; 16] = [
    "white_banner",
    "orange_banner",
    "magenta_banner",
    "light_blue_banner",
    "yellow_banner",
    "lime_banner",
    "pink_banner",
    "gray_banner",
    "light_gray_banner",
    "cyan_banner",
    "purple_banner",
    "blue_banner",
    "brown_banner",
    "green_banner",
    "red_banner",
    "black_banner",
];

const VANILLA_LOOM_DYE_ITEM_NAMES: [&str; 16] = [
    "white_dye",
    "orange_dye",
    "magenta_dye",
    "light_blue_dye",
    "yellow_dye",
    "lime_dye",
    "pink_dye",
    "gray_dye",
    "light_gray_dye",
    "cyan_dye",
    "purple_dye",
    "blue_dye",
    "brown_dye",
    "green_dye",
    "red_dye",
    "black_dye",
];

const VANILLA_LOOM_PATTERN_ITEM_NAMES: [&str; 8] = [
    "flower_banner_pattern",
    "creeper_banner_pattern",
    "skull_banner_pattern",
    "mojang_banner_pattern",
    "globe_banner_pattern",
    "piglin_banner_pattern",
    "flow_banner_pattern",
    "guster_banner_pattern",
];

fn vanilla_loom_item_ids(names: &[&str], expected: usize, label: &str) -> HashSet<i32> {
    let ids: HashSet<i32> = names
        .iter()
        .map(|name| {
            vanilla_item_id(name)
                .unwrap_or_else(|| panic!("missing Vanilla 1.21.1 loom item {name}"))
        })
        .collect();
    assert_eq!(
        ids.len(),
        expected,
        "Vanilla loom {label} IDs must be unique"
    );
    ids
}

fn vanilla_loom_banner_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        vanilla_loom_item_ids(
            &VANILLA_LOOM_BANNER_ITEM_NAMES,
            VANILLA_LOOM_BANNER_ITEM_NAMES.len(),
            "banner",
        )
    })
}

fn vanilla_loom_dye_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        vanilla_loom_item_ids(
            &VANILLA_LOOM_DYE_ITEM_NAMES,
            VANILLA_LOOM_DYE_ITEM_NAMES.len(),
            "dye",
        )
    })
}

fn vanilla_loom_pattern_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        vanilla_loom_item_ids(
            &VANILLA_LOOM_PATTERN_ITEM_NAMES,
            VANILLA_LOOM_PATTERN_ITEM_NAMES.len(),
            "pattern",
        )
    })
}

const VANILLA_SHULKER_BOX_ITEM_NAMES: [&str; 17] = [
    "shulker_box",
    "white_shulker_box",
    "orange_shulker_box",
    "magenta_shulker_box",
    "light_blue_shulker_box",
    "yellow_shulker_box",
    "lime_shulker_box",
    "pink_shulker_box",
    "gray_shulker_box",
    "light_gray_shulker_box",
    "cyan_shulker_box",
    "purple_shulker_box",
    "blue_shulker_box",
    "brown_shulker_box",
    "green_shulker_box",
    "red_shulker_box",
    "black_shulker_box",
];

fn vanilla_shulker_box_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        let ids: HashSet<i32> = VANILLA_SHULKER_BOX_ITEM_NAMES
            .iter()
            .map(|name| {
                vanilla_item_id(name)
                    .unwrap_or_else(|| panic!("missing Vanilla 1.21.1 item {name}"))
            })
            .collect();
        assert_eq!(
            ids.len(),
            VANILLA_SHULKER_BOX_ITEM_NAMES.len(),
            "Vanilla shulker-box item catalog must contain 17 unique IDs"
        );
        ids
    })
}

const VANILLA_BREWING_INGREDIENT_ITEM_NAMES: [&str; 21] = [
    "glowstone_dust",
    "redstone",
    "nether_wart",
    "breeze_rod",
    "slime_block",
    "stone",
    "cobweb",
    "golden_carrot",
    "fermented_spider_eye",
    "magma_cream",
    "rabbit_foot",
    "sugar",
    "turtle_helmet",
    "pufferfish",
    "glistering_melon_slice",
    "spider_eye",
    "ghast_tear",
    "blaze_powder",
    "phantom_membrane",
    "gunpowder",
    "dragon_breath",
];

/// Vanilla 1.21.1 BrewingRecipeRegistry.registerDefaults ingredient set.
/// Modded additions are intentionally not guessed; callers need an explicit
/// synchronized allowlist before adding non-Vanilla ingredient support.
fn vanilla_brewing_ingredient_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        let ids: HashSet<i32> = VANILLA_BREWING_INGREDIENT_ITEM_NAMES
            .iter()
            .map(|name| {
                vanilla_item_id(name)
                    .unwrap_or_else(|| panic!("missing Vanilla 1.21.1 brewing ingredient {name}"))
            })
            .collect();
        assert_eq!(
            ids.len(),
            VANILLA_BREWING_INGREDIENT_ITEM_NAMES.len(),
            "Vanilla brewing ingredient catalog must contain 21 unique IDs"
        );
        ids
    })
}
/// Vanilla Java 1.21.1 ScreenHandlerType raw IDs relevant to this adapter.
///
/// The vanilla menu registry is local and is not included in the Configuration
/// registry-sync packets. IDs follow ScreenHandlerType's static registration
/// order in the pinned 1.21.1 client/server sources. Unknown IDs are not guessed.
fn vanilla_1_21_1_menu_key(id: i32) -> Option<&'static str> {
    match id {
        0 => Some("minecraft:generic_9x1"),
        1 => Some("minecraft:generic_9x2"),
        2 => Some("minecraft:generic_9x3"),
        3 => Some("minecraft:generic_9x4"),
        4 => Some("minecraft:generic_9x5"),
        5 => Some("minecraft:generic_9x6"),
        6 => Some("minecraft:generic_3x3"),
        7 => Some("minecraft:crafter_3x3"),
        8 => Some("minecraft:anvil"),
        9 => Some("minecraft:beacon"),
        10 => Some("minecraft:blast_furnace"),
        11 => Some("minecraft:brewing_stand"),
        14 => Some("minecraft:furnace"),
        15 => Some("minecraft:grindstone"),
        16 => Some("minecraft:hopper"),
        17 => Some("minecraft:lectern"),
        18 => Some("minecraft:loom"),
        19 => Some("minecraft:merchant"),
        12 => Some("minecraft:crafting"),
        13 => Some("minecraft:enchantment"),
        20 => Some("minecraft:shulker_box"),
        21 => Some("minecraft:smithing"),
        22 => Some("minecraft:smoker"),
        23 => Some("minecraft:cartography_table"),
        24 => Some("minecraft:stonecutter"),
        _ => None,
    }
}

/// One open server-side container view.
#[derive(Debug, Clone)]
pub struct InventoryWindow {
    pub inventory_type: Option<i32>,
    /// Registry key resolved from the pinned vanilla 1.21.1 menu ID table.
    pub inventory_type_key: Option<String>,
    pub title: Option<Value>,
    /// Server-synchronized handler properties (for example, Lectern current page).
    pub properties: BTreeMap<i16, i16>,
    pub container: ContainerState,
}

/// State changes produced by server inventory packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryUpdate {
    Ignored,
    PlayerInventorySynced {
        slots: usize,
    },
    WindowSynced {
        window_id: u8,
        slots: usize,
    },
    SlotChanged {
        window_id: i32,
        slot: i16,
    },
    CursorChanged,
    WindowOpened {
        window_id: u8,
    },
    WindowClosed {
        window_id: u8,
    },
    WindowPropertyChanged {
        window_id: u8,
        property: i16,
        value: i16,
    },
}

/// Resolution of one locally predicted inventory action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryActionResolution {
    Confirmed,
    Corrected,
    Invalidated,
    Unconfirmed,
}

/// Why an optimistic inventory action could no longer be correlated safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryActionInvalidation {
    WindowReplaced,
    WindowClosed,
    Timeout,
}

/// A bounded event emitted when a prediction is reconciled with server state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryActionEvent {
    pub action_id: u64,
    pub sync_id: u8,
    pub resolution: InventoryActionResolution,
    pub revision: Option<i32>,
    pub changed_slots: Vec<i16>,
    pub mismatched_slots: Vec<i16>,
    pub cursor_mismatch: bool,
    pub reason: Option<InventoryActionInvalidation>,
}

#[derive(Debug, Clone)]
struct PendingSlotChange {
    before: ItemStack,
    expected: ItemStack,
    observed: bool,
}

#[derive(Debug, Clone)]
struct PendingInventoryAction {
    id: u64,
    sync_id: u8,
    baseline_revision: i32,
    expected_slots: BTreeMap<i16, PendingSlotChange>,
    before_cursor: ItemStack,
    expected_cursor: ItemStack,
    cursor_changed: bool,
    cursor_observed: bool,
    observed_revision: Option<i32>,
    mismatched_slots: BTreeSet<i16>,
    cursor_mismatch: bool,
    deadline: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredictedDropResolution {
    Observed,
    Unobserved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredictedDropEvent {
    pub action_id: u64,
    pub sync_id: u8,
    pub stack: ItemStack,
    pub entity_id: Option<i32>,
    pub resolution: PredictedDropResolution,
}

/// The entity_destroy packet does not identify whether an ItemEntity was
/// picked up, merged, expired, or removed for another server-side reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEntityRemovalCause {
    Undetermined,
}

/// Last known non-empty stack for an ItemEntity removed from the client world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemEntityRemovedEvent {
    pub entity_id: i32,
    pub stack: ItemStack,
    pub cause: ItemEntityRemovalCause,
}

#[derive(Debug, Clone)]
struct PendingPredictedDrop {
    action_id: u64,
    sync_id: u8,
    stack: ItemStack,
    deadline: Instant,
}

/// Inventory packet decoding or synchronization failure.
#[derive(Debug, Error)]
pub enum InventoryRuntimeError {
    #[error("inventory packet is missing or has an invalid field: {0}")]
    InvalidField(&'static str),
    #[error("unsupported negative inventory window ID {0}")]
    InvalidWindowId(i32),
    #[error("player inventory slot {0} is outside 0..=40")]
    InvalidPlayerInventorySlot(i16),
    #[error("slot {slot} is outside window {window_id} bounds 0..{slot_count}")]
    InvalidSlotIndex {
        window_id: i32,
        slot: i16,
        slot_count: usize,
    },
    #[error("window {window_id} full sync has {actual} slots; expected {expected}")]
    InvalidSlotCount {
        window_id: i32,
        expected: usize,
        actual: usize,
    },
    #[error("there is no active container window for this operation")]
    NoActiveWindow,
    #[error("quick-move routing is not defined for vanilla screen-handler type {0:?}")]
    UnsupportedQuickMoveHandler(Option<i32>),
    #[error("furnace quick-move requires synchronized cooking recipes and item fuel tags")]
    FurnaceKnowledgeUnavailable,
    #[error("stonecutter quick-move requires synchronized stonecutting recipes")]
    StonecuttingKnowledgeUnavailable,
    #[error("beacon quick-move requires synchronized beacon payment item tags")]
    BeaconPaymentKnowledgeUnavailable,
    #[error("Crafter quick-move requires synchronized input-slot enabled states")]
    CrafterKnowledgeUnavailable,
    #[error("crafting result prediction requires recipe remainders and crafting side effects")]
    CraftingResultPredictionUnavailable,
    #[error("crafting result prediction requires a server-confirmed selected hotbar slot")]
    MissingSelectedHotbarSlot,
    #[error(transparent)]
    CraftingTake(#[from] CraftingTakeError),
    #[error(
        "screen-handler type {inventory_type} expects {expected_slots} slots, but received {actual_slots}"
    )]
    InvalidQuickMoveLayout {
        inventory_type: i32,
        expected_slots: usize,
        actual_slots: usize,
    },
    #[error("active inventory window {0} is missing from runtime state")]
    MissingActiveWindow(u8),
    #[error("too many inventory actions are awaiting authoritative reconciliation")]
    TooManyPendingActions,
    #[error("too many predicted world drops are awaiting entity observations")]
    TooManyPendingDrops,
    #[error("inventory prediction is blocked until a full authoritative sync arrives")]
    AuthoritativeResyncRequired,
    #[error(transparent)]
    Stack(#[from] InventoryError),
}

/// Recipe and player selection state needed for the specialized crafting click.
pub(crate) struct CraftingPredictionContext<'a> {
    pub(crate) recipes: &'a RecipeRuntime,
    pub(crate) selected_hotbar_slot: Option<u8>,
}

/// The latest server-authoritative view of the player's inventory and windows.
#[derive(Debug, Clone)]
pub struct InventoryRuntime {
    player: ContainerState,
    /// True only after a complete authoritative window-0 content packet.
    /// Empty defaults are otherwise indistinguishable from a real empty hand.
    player_inventory_synced: bool,
    windows: BTreeMap<u8, InventoryWindow>,
    opened_window: Option<u8>,
    cursor: ItemStack,
    next_action_id: u64,
    pending_actions: VecDeque<PendingInventoryAction>,
    action_events: VecDeque<InventoryActionEvent>,
    pending_drop_predictions: VecDeque<PendingPredictedDrop>,
    drop_events: VecDeque<PredictedDropEvent>,
    tracked_item_entities: HashMap<i32, ItemStack>,
    item_entity_removed_events: VecDeque<ItemEntityRemovedEvent>,
    resync_sync_id: Option<u8>,
}

impl Default for InventoryRuntime {
    fn default() -> Self {
        Self {
            player: ContainerState::new(0, 0, PLAYER_INVENTORY_SLOTS),
            player_inventory_synced: false,
            windows: BTreeMap::new(),
            opened_window: None,
            cursor: ItemStack::empty(),
            next_action_id: 1,
            pending_actions: VecDeque::new(),
            action_events: VecDeque::new(),
            pending_drop_predictions: VecDeque::new(),
            drop_events: VecDeque::new(),
            tracked_item_entities: HashMap::new(),
            item_entity_removed_events: VecDeque::new(),
            resync_sync_id: None,
        }
    }
}

impl InventoryRuntime {
    /// Register a prediction on the speculative copy after its packet has
    /// been encoded, but before the copy is committed. A failed socket write
    /// therefore discards both the prediction and its reconciliation record.
    pub(crate) fn register_predicted_action(
        &mut self,
        before: &Self,
        packet: &ClickPacket,
    ) -> Result<Option<u64>, InventoryRuntimeError> {
        self.expire_pending_actions(Instant::now());
        if self.resync_sync_id.is_some() {
            return Err(InventoryRuntimeError::AuthoritativeResyncRequired);
        }
        let before_cursor = before.cursor.clone();
        let expected_cursor = packet.cursor.clone();
        let cursor_changed = before_cursor != expected_cursor;
        let mut expected_slots = BTreeMap::new();

        for changed in &packet.changed_slots {
            let Some(previous) = before.slot_for_sync(packet.sync_id, changed.slot) else {
                continue;
            };
            if previous != changed.stack {
                expected_slots.insert(
                    changed.slot,
                    PendingSlotChange {
                        before: previous,
                        expected: changed.stack.clone(),
                        observed: false,
                    },
                );
            }
        }

        let new_drops = self.newly_predicted_drops(before);
        if expected_slots.is_empty() && !cursor_changed && new_drops.is_empty() {
            // No observable state transition was predicted (e.g. a Quick
            // Craft stage packet). The protocol has no per-click ack packet.
            return Ok(None);
        }
        if self.pending_actions.len() >= MAX_PENDING_INVENTORY_ACTIONS {
            return Err(InventoryRuntimeError::TooManyPendingActions);
        }
        if self.pending_drop_predictions.len() + new_drops.len() > MAX_PENDING_DROP_PREDICTIONS {
            return Err(InventoryRuntimeError::TooManyPendingDrops);
        }

        let baseline_revision = before
            .revision_for_sync(packet.sync_id)
            .unwrap_or(packet.revision);
        let id = self.next_action_id;
        self.next_action_id = self.next_action_id.wrapping_add(1).max(1);
        for (sync_id, stack) in new_drops {
            self.pending_drop_predictions
                .push_back(PendingPredictedDrop {
                    action_id: id,
                    sync_id,
                    stack,
                    deadline: Instant::now() + DROP_OBSERVATION_TIMEOUT,
                });
        }
        self.pending_actions.push_back(PendingInventoryAction {
            id,
            sync_id: packet.sync_id,
            baseline_revision,
            expected_slots,
            before_cursor,
            expected_cursor,
            cursor_changed,
            cursor_observed: false,
            observed_revision: None,
            mismatched_slots: BTreeSet::new(),
            cursor_mismatch: false,
            deadline: Instant::now() + INVENTORY_ACTION_TIMEOUT,
        });
        Ok(Some(id))
    }

    fn newly_predicted_drops(&self, before: &Self) -> Vec<(u8, ItemStack)> {
        let mut result = Vec::new();
        append_new_drop_entries(0, &self.player, Some(&before.player), &mut result);
        for (sync_id, window) in &self.windows {
            append_new_drop_entries(
                *sync_id,
                &window.container,
                before.windows.get(sync_id).map(|old| &old.container),
                &mut result,
            );
        }
        result
    }

    /// Number of predicted drops not yet matched to a nearby authoritative
    /// ItemEntity update.
    pub fn pending_drop_prediction_count(&self) -> usize {
        self.pending_drop_predictions.len()
    }

    /// Drain world-drop reconciliation events. Observed means a matching
    /// server ItemEntity stack was received; Unobserved means no matching
    /// entity update arrived within the bounded observation window.
    pub fn take_drop_events(&mut self) -> Vec<PredictedDropEvent> {
        self.drop_events.drain(..).collect()
    }

    /// Remember the latest non-empty stack payload for lifecycle reporting.
    ///
    /// This is independent of drop prediction matching: ItemEntities are
    /// tracked even before the player position is authoritative or when they
    /// are too far away to confirm a local drop prediction.
    pub(crate) fn track_item_entity_stack(&mut self, entity_id: i32, stack: &ItemStack) {
        if !stack.is_empty() {
            self.tracked_item_entities.insert(entity_id, stack.clone());
        }
    }

    /// Forget an ItemEntity after the server removes it from the world.
    ///
    /// Protocol 767 supplies only entity IDs in entity_destroy; it does not
    /// say whether removal was caused by pickup, merge, despawn, or another
    /// server-side action. Callers must not infer a specific cause.
    pub(crate) fn observe_item_entity_removed(&mut self, entity_id: i32) {
        let Some(stack) = self.tracked_item_entities.remove(&entity_id) else {
            return;
        };
        if self.item_entity_removed_events.len() == MAX_ITEM_ENTITY_REMOVAL_EVENTS {
            self.item_entity_removed_events.pop_front();
        }
        self.item_entity_removed_events
            .push_back(ItemEntityRemovedEvent {
                entity_id,
                stack,
                cause: ItemEntityRemovalCause::Undetermined,
            });
    }

    /// Drain ItemEntity removal notifications in server packet order.
    pub fn take_item_entity_removed_events(&mut self) -> Vec<ItemEntityRemovedEvent> {
        self.item_entity_removed_events.drain(..).collect()
    }

    /// Number of ItemEntity stacks retained for later lifecycle notifications.
    pub fn tracked_item_entity_count(&self) -> usize {
        self.tracked_item_entities.len()
    }

    /// Correlate an actual ItemEntity stack update with predicted drops.
    ///
    /// Entity metadata updates are only passed here when the server changes
    /// the ItemEntity tracked STACK field. Position proximity prevents
    /// unrelated same-item entities elsewhere in the world from being treated
    /// as evidence. One merged entity may satisfy multiple predictions, but
    /// only when its count covers their aggregate predicted count.
    pub(crate) fn observe_item_entity_stack(
        &mut self,
        entity_id: i32,
        actual_stack: &ItemStack,
        entity_position: [f64; 3],
        player_position: [f64; 3],
        now: Instant,
    ) {
        if actual_stack.is_empty() {
            return;
        }
        let distance_squared = (0..3)
            .map(|axis| {
                let delta = entity_position[axis] - player_position[axis];
                delta * delta
            })
            .sum::<f64>();
        if !distance_squared.is_finite() || distance_squared > DROP_OBSERVATION_RADIUS_SQUARED {
            return;
        }

        let mut aggregate_count = 0_i32;
        let mut matched_indices = Vec::new();
        for (index, prediction) in self.pending_drop_predictions.iter().enumerate() {
            if now >= prediction.deadline || !same_stack_kind(&prediction.stack, actual_stack) {
                continue;
            }
            let next_count = aggregate_count.saturating_add(prediction.stack.count);
            if next_count > actual_stack.count {
                continue;
            }
            aggregate_count = next_count;
            matched_indices.push(index);
        }
        if matched_indices.is_empty() {
            return;
        }

        for index in matched_indices.into_iter().rev() {
            let Some(prediction) = self.pending_drop_predictions.remove(index) else {
                continue;
            };
            self.remove_container_pending_drop(prediction.sync_id, &prediction.stack);
            self.push_drop_event(PredictedDropEvent {
                action_id: prediction.action_id,
                sync_id: prediction.sync_id,
                stack: prediction.stack,
                entity_id: Some(entity_id),
                resolution: PredictedDropResolution::Observed,
            });
        }
    }

    fn remove_container_pending_drop(&mut self, sync_id: u8, stack: &ItemStack) {
        let drops = if sync_id == 0 {
            &mut self.player.pending_drops
        } else if let Some(window) = self.windows.get_mut(&sync_id) {
            &mut window.container.pending_drops
        } else {
            return;
        };
        if let Some(index) = drops.iter().position(|candidate| candidate == stack) {
            drops.remove(index);
        }
    }

    fn push_drop_event(&mut self, event: PredictedDropEvent) {
        if self.drop_events.len() == MAX_DROP_RECONCILIATION_EVENTS {
            self.drop_events.pop_front();
        }
        self.drop_events.push_back(event);
    }

    /// IDs of speculative actions still waiting for server-side evidence.
    pub fn pending_action_ids(&self) -> Vec<u64> {
        self.pending_actions
            .iter()
            .map(|action| action.id)
            .collect()
    }

    /// Drain action resolutions generated by authoritative inventory packets
    /// or by deadline expiration.
    ///
    /// This method also advances the timeout state machine. Callers do not need
    /// another inbound packet to observe an Unconfirmed outcome when a server
    /// accepts a predicted action but sends no slot echo.
    pub fn take_action_events(&mut self) -> Vec<InventoryActionEvent> {
        self.expire_pending_actions(Instant::now());
        self.action_events.drain(..).collect()
    }

    /// True when an authoritative correction invalidated part of the prediction
    /// chain and a complete snapshot is required before another click.
    pub fn needs_authoritative_resync(&self) -> bool {
        self.resync_sync_id.is_some()
    }

    /// Expire action correlations when the network reader advances or an
    /// Agent drains action events. There is no vanilla per-click acknowledgement
    /// packet, so timeout reports Unconfirmed and keeps the local prediction:
    /// silence alone is not evidence that the server rejected the click.
    pub(crate) fn expire_pending_actions(&mut self, now: Instant) {
        // Protocol 767 has no positive acknowledgement for a successful
        // Click Container. Silence is therefore not evidence of rejection:
        // retain the optimistic state, but retire stale correlation records as
        // timed out so routine play cannot deadlock after many valid clicks.
        let mut index = 0;
        while index < self.pending_actions.len() {
            if now >= self.pending_actions[index].deadline {
                let action = self.pending_actions.remove(index).expect("index is valid");
                self.push_action_event(InventoryActionEvent {
                    action_id: action.id,
                    sync_id: action.sync_id,
                    resolution: InventoryActionResolution::Unconfirmed,
                    revision: action.observed_revision,
                    changed_slots: action.expected_slots.keys().copied().collect(),
                    mismatched_slots: Vec::new(),
                    cursor_mismatch: false,
                    reason: Some(InventoryActionInvalidation::Timeout),
                });
            } else {
                index += 1;
            }
        }

        let mut drop_index = 0;
        while drop_index < self.pending_drop_predictions.len() {
            if now >= self.pending_drop_predictions[drop_index].deadline {
                let prediction = self
                    .pending_drop_predictions
                    .remove(drop_index)
                    .expect("drop index is valid");
                self.remove_container_pending_drop(prediction.sync_id, &prediction.stack);
                self.push_drop_event(PredictedDropEvent {
                    action_id: prediction.action_id,
                    sync_id: prediction.sync_id,
                    stack: prediction.stack,
                    entity_id: None,
                    resolution: PredictedDropResolution::Unobserved,
                });
            } else {
                drop_index += 1;
            }
        }
    }

    fn push_action_event(&mut self, event: InventoryActionEvent) {
        if self.action_events.len() == MAX_INVENTORY_ACTION_EVENTS {
            self.action_events.pop_front();
        }
        self.action_events.push_back(event);
    }

    fn slot_for_sync(&self, sync_id: u8, slot: i16) -> Option<ItemStack> {
        let index = usize::try_from(slot).ok()?;
        if sync_id == 0 {
            self.player.slots.get(index).cloned()
        } else {
            self.windows
                .get(&sync_id)?
                .container
                .slots
                .get(index)
                .cloned()
        }
    }

    fn revision_for_sync(&self, sync_id: u8) -> Option<i32> {
        if sync_id == 0 {
            Some(self.player.revision)
        } else {
            self.windows
                .get(&sync_id)
                .map(|window| window.container.revision)
        }
    }

    fn set_slot_for_sync(&mut self, sync_id: u8, slot: i16, stack: ItemStack) {
        let Ok(index) = usize::try_from(slot) else {
            return;
        };
        if sync_id == 0 {
            if let Some(target) = self.player.slots.get_mut(index) {
                *target = stack;
            }
            if (36..=44).contains(&index)
                && let Some(active_window) = self.opened_window
            {
                self.sync_window_slot_from_player_slot(active_window, index);
            }
        } else if let Some(window) = self.windows.get_mut(&sync_id)
            && let Some(target) = window.container.slots.get_mut(index)
        {
            *target = stack;
            self.sync_player_slot_from_window(sync_id, index);
        }
    }

    fn rollback_pending_actions(&mut self) {
        // Roll back each field once, to the state before the first pending
        // action that touched it. If any later update for that field has been
        // observed, preserve the newer authoritative value.
        let actions: Vec<_> = self.pending_actions.iter().cloned().collect();
        let mut initial_slots = BTreeMap::new();
        let mut observed_slots = HashSet::new();
        let mut initial_cursor = None;
        let mut cursor_observed = false;

        for action in &actions {
            for (slot, change) in &action.expected_slots {
                initial_slots
                    .entry((action.sync_id, *slot))
                    .or_insert_with(|| change.before.clone());
                if change.observed {
                    observed_slots.insert((action.sync_id, *slot));
                }
            }
            if action.cursor_changed {
                initial_cursor.get_or_insert_with(|| action.before_cursor.clone());
                cursor_observed |= action.cursor_observed;
            }
        }

        for ((sync_id, slot), stack) in initial_slots {
            if !observed_slots.contains(&(sync_id, slot)) {
                self.set_slot_for_sync(sync_id, slot, stack);
            }
        }
        if !cursor_observed && let Some(cursor) = initial_cursor {
            self.cursor = cursor;
        }
        self.sync_cursor_to_windows();
    }

    fn invalidate_pending_actions(
        &mut self,
        resolution: InventoryActionResolution,
        reason: Option<InventoryActionInvalidation>,
        rollback: bool,
        needs_resync: bool,
    ) {
        if self.pending_actions.is_empty() {
            return;
        }
        let sync_id = self.pending_actions.front().map(|action| action.sync_id);
        if rollback {
            self.rollback_pending_actions();
        }
        let actions = std::mem::take(&mut self.pending_actions);
        for action in actions {
            self.push_action_event(InventoryActionEvent {
                action_id: action.id,
                sync_id: action.sync_id,
                resolution,
                revision: action.observed_revision,
                changed_slots: action.expected_slots.keys().copied().collect(),
                mismatched_slots: action.mismatched_slots.iter().copied().collect(),
                cursor_mismatch: action.cursor_mismatch,
                reason,
            });
        }
        self.resync_sync_id = if needs_resync { sync_id } else { None };
    }

    fn maybe_confirm_action_at(&mut self, index: usize) {
        let complete = self.pending_actions.get(index).is_some_and(|action| {
            action.expected_slots.values().all(|change| change.observed)
                && (!action.cursor_changed || action.cursor_observed)
        });
        if !complete {
            return;
        }
        if let Some(action) = self.pending_actions.remove(index) {
            let resolution = if action.mismatched_slots.is_empty() && !action.cursor_mismatch {
                InventoryActionResolution::Confirmed
            } else {
                InventoryActionResolution::Corrected
            };
            self.push_action_event(InventoryActionEvent {
                action_id: action.id,
                sync_id: action.sync_id,
                resolution,
                revision: action.observed_revision,
                changed_slots: action.expected_slots.keys().copied().collect(),
                mismatched_slots: action.mismatched_slots.into_iter().collect(),
                cursor_mismatch: action.cursor_mismatch,
                reason: None,
            });
        }
    }

    fn observe_server_slot(&mut self, sync_id: u8, revision: i32, slot: i16, stack: &ItemStack) {
        self.observe_server_slot_inner(sync_id, Some(revision), slot, stack);
    }

    /// Window ID -2 carries a PlayerInventory index and has no ScreenHandler
    /// revision. It can safely correlate with window 0 only when the player
    /// screen is active; while another handler is open it remains a global
    /// inventory update, not proof about that handler's click sequence.
    fn observe_player_inventory_slot(&mut self, inventory_index: usize, stack: &ItemStack) {
        if self.opened_window.is_none() {
            let screen_slot = player_inventory_window_zero_slot(inventory_index);
            self.observe_server_slot_inner(0, None, screen_slot as i16, stack);
        }
    }

    fn observe_server_slot_inner(
        &mut self,
        sync_id: u8,
        revision: Option<i32>,
        slot: i16,
        stack: &ItemStack,
    ) {
        let is_newer = |action: &PendingInventoryAction| {
            revision.is_none_or(|revision| revision.wrapping_sub(action.baseline_revision) > 0)
        };
        let matching_action =
            self.pending_actions
                .iter()
                .enumerate()
                .find_map(|(index, action)| {
                    if action.sync_id != sync_id || !is_newer(action) {
                        return None;
                    }
                    action
                        .expected_slots
                        .get(&slot)
                        .filter(|change| change.expected == *stack)
                        .map(|_| index)
                });
        let (index, mismatch) = if let Some(index) = matching_action {
            (index, false)
        } else {
            let corrected_action =
                self.pending_actions
                    .iter()
                    .enumerate()
                    .find_map(|(index, action)| {
                        (action.sync_id == sync_id
                            && is_newer(action)
                            && action.expected_slots.contains_key(&slot))
                        .then_some(index)
                    });
            let Some(index) = corrected_action else {
                return;
            };
            (index, true)
        };

        if let Some(action) = self.pending_actions.get_mut(index) {
            if let Some(change) = action.expected_slots.get_mut(&slot) {
                change.observed = true;
            }
            action.observed_revision = revision;
            if mismatch {
                action.mismatched_slots.insert(slot);
            }
        }
        // A slot update is authoritative only for that slot. Do not roll back
        // predictions for unrelated slots/cursor or block the next action.
        self.maybe_confirm_action_at(index);
    }

    fn observe_server_cursor(&mut self, stack: &ItemStack) {
        let matching_action = self
            .pending_actions
            .iter()
            .rposition(|action| action.cursor_changed && action.expected_cursor == *stack);
        let (index, mismatch) = if let Some(index) = matching_action {
            (index, false)
        } else {
            let corrected_action = self
                .pending_actions
                .iter()
                .rposition(|action| action.cursor_changed);
            let Some(index) = corrected_action else {
                return;
            };
            (index, true)
        };

        if let Some(action) = self.pending_actions.get_mut(index) {
            action.cursor_observed = true;
            action.cursor_mismatch |= mismatch;
        }
        self.maybe_confirm_action_at(index);
    }

    fn observe_full_sync(
        &mut self,
        sync_id: u8,
        revision: i32,
        stacks: &[ItemStack],
        cursor: &ItemStack,
    ) {
        if self.pending_actions.is_empty()
            || !self
                .pending_actions
                .iter()
                .all(|action| action.sync_id == sync_id)
        {
            if self.resync_sync_id == Some(sync_id) {
                self.resync_sync_id = None;
            }
            return;
        }

        // A full Set Container Content packet is authoritative even when its
        // state ID equals the click's baseline: this is how a rejected/no-op
        // action can be reconciled without a revision increment.
        let mut expected_slots = BTreeMap::new();
        let mut expected_cursor = self.cursor.clone();
        for action in &self.pending_actions {
            for (slot, change) in &action.expected_slots {
                expected_slots.insert(*slot, change.expected.clone());
            }
            expected_cursor = action.expected_cursor.clone();
        }
        let mismatched_slots: Vec<i16> = expected_slots
            .iter()
            .filter_map(|(slot, expected)| {
                let actual = usize::try_from(*slot)
                    .ok()
                    .and_then(|index| stacks.get(index));
                (!actual.is_some_and(|actual| actual == expected)).then_some(*slot)
            })
            .collect();
        let cursor_mismatch = expected_cursor != *cursor;
        let resolution = if mismatched_slots.is_empty() && !cursor_mismatch {
            InventoryActionResolution::Confirmed
        } else {
            InventoryActionResolution::Corrected
        };
        let actions = std::mem::take(&mut self.pending_actions);
        for action in actions {
            self.push_action_event(InventoryActionEvent {
                action_id: action.id,
                sync_id: action.sync_id,
                resolution,
                revision: Some(revision),
                changed_slots: action.expected_slots.keys().copied().collect(),
                mismatched_slots: mismatched_slots.clone(),
                cursor_mismatch,
                reason: None,
            });
        }
        self.resync_sync_id = None;
    }

    fn invalidate_for_window_change(
        &mut self,
        resolution: InventoryActionResolution,
        reason: InventoryActionInvalidation,
    ) {
        self.invalidate_pending_actions(resolution, Some(reason), true, false);
        self.resync_sync_id = None;
    }

    /// Apply the inventory-related clientbound Play packet subset.
    pub fn apply_packet(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        match name {
            "window_items" => self.apply_window_items(data),
            "set_slot" => self.apply_set_slot(data),
            "open_window" => self.apply_open_window(data),
            "open_horse_window" => self.apply_open_horse_window(data),
            "craft_progress_bar" => self.apply_window_property(data),
            "close_window" => self.apply_close_window(data),
            _ => Ok(InventoryUpdate::Ignored),
        }
    }

    /// Produce a speculative copy and Click Container payload without
    /// mutating this authoritative snapshot. The caller can commit the copy
    /// only after its outbound write succeeds.
    pub fn predict_click(
        &self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        quick_move_targets: &[usize],
    ) -> Result<(Self, ClickPacket), InventoryRuntimeError> {
        let mut predicted = self.clone();
        let packet = predicted.click(slot, button, action, creative, quick_move_targets)?;
        Ok((predicted, packet))
    }

    /// Predict a click with the synchronized recipe snapshot available.
    ///
    /// The ordinary inventory predictor deliberately has no recipe dependency.
    /// This contextual entry point handles the standard 2x2 player and 3x3
    /// crafting result slots; every other click retains the existing inventory
    /// path. Crafting inputs, player inventory, and cursor are updated together
    /// in a cloned snapshot. The server remains authoritative.
    pub(crate) fn predict_click_with_crafting(
        &self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        quick_move_targets: &[usize],
        context: CraftingPredictionContext<'_>,
    ) -> Result<(Self, ClickPacket), InventoryRuntimeError> {
        let is_player_result_slot = self.opened_window.is_none()
            && slot == 0
            && self
                .player
                .slots
                .first()
                .is_some_and(|stack| !stack.is_empty());
        if is_player_result_slot {
            if action != SlotClickAction::Pickup || !matches!(button, 0 | 1) || creative {
                return Err(InventoryRuntimeError::CraftingResultPredictionUnavailable);
            }
            let selected_hotbar_slot = context
                .selected_hotbar_slot
                .ok_or(InventoryRuntimeError::MissingSelectedHotbarSlot)?;
            if selected_hotbar_slot > 8 {
                return Err(CraftingTakeError::InvalidSelectedHotbarSlot.into());
            }
            let before_slots = self.player.slots.clone();
            let mut normalized_grid = vec![ItemStack::empty(); 9];
            for (slot, cell) in [1usize, 2, 3, 4].into_iter().zip([0usize, 1, 3, 4]) {
                normalized_grid[cell] = before_slots[slot].clone();
            }
            let current_output = before_slots[0].clone();
            let plan = context.recipes.plan_crafting_result_take(
                &normalized_grid,
                &current_output,
                &self.player.cursor,
                &self.player_inventory_snapshot(),
                usize::from(selected_hotbar_slot),
                if button == 0 {
                    CraftingTakeButton::Left
                } else {
                    CraftingTakeButton::Right
                },
            )?;
            let Some(plan) = plan else {
                return Ok((
                    self.clone(),
                    ClickPacket {
                        sync_id: 0,
                        revision: self.player.revision,
                        slot,
                        button,
                        action,
                        changed_slots: Vec::new(),
                        cursor: self.player.cursor.clone(),
                    },
                ));
            };
            if !context
                .recipes
                .crafting_grid_prediction_safe(&plan.crafting_grid)
            {
                return Err(CraftingTakeError::RecipeMatchUnavailable.into());
            }
            let next_output = match context
                .recipes
                .matching_crafting_recipes(&plan.crafting_grid)
                .as_slice()
            {
                [] => ItemStack::empty(),
                [recipe] => recipe.result().clone(),
                _ => return Err(CraftingTakeError::RecipeMatchUnavailable.into()),
            };
            let mut predicted = self.clone();
            predicted.player.slots[0] = next_output;
            for (cell, player_slot) in [(0usize, 1usize), (1, 2), (3, 3), (4, 4)] {
                predicted.player.slots[player_slot] = plan.crafting_grid[cell].clone();
            }
            for (inventory_index, stack) in plan.player_inventory.iter().enumerate() {
                predicted.player.slots[player_inventory_window_zero_slot(inventory_index)] =
                    stack.clone();
            }
            predicted.player.cursor = plan.cursor.clone();
            predicted.cursor = plan.cursor.clone();
            predicted.player.pending_drops.extend(plan.world_drops);
            let changed_slots = before_slots
                .iter()
                .zip(&predicted.player.slots)
                .enumerate()
                .filter(|(_, (before, after))| before != after)
                .map(|(index, (_, after))| ChangedSlot {
                    slot: index as i16,
                    stack: after.clone(),
                })
                .collect();
            let cursor = predicted.player.cursor.clone();
            return Ok((
                predicted,
                ClickPacket {
                    sync_id: 0,
                    revision: self.player.revision,
                    slot,
                    button,
                    action,
                    changed_slots,
                    cursor,
                },
            ));
        }
        let is_result_slot = self
            .opened_window
            .and_then(|window_id| self.windows.get(&window_id))
            .is_some_and(|window| {
                window.inventory_type_key.as_deref() == Some("minecraft:crafting")
                    && slot == 0
                    && window
                        .container
                        .slots
                        .first()
                        .is_some_and(|stack| !stack.is_empty())
            });

        if !is_result_slot {
            return self.predict_click(slot, button, action, creative, quick_move_targets);
        }

        if action == SlotClickAction::QuickMove {
            if !matches!(button, 0 | 1) || creative {
                return Err(InventoryRuntimeError::CraftingResultPredictionUnavailable);
            }
            let selected_hotbar_slot = context
                .selected_hotbar_slot
                .ok_or(InventoryRuntimeError::MissingSelectedHotbarSlot)?;
            if selected_hotbar_slot > 8 {
                return Err(CraftingTakeError::InvalidSelectedHotbarSlot.into());
            }

            let window_id = self
                .opened_window
                .ok_or(InventoryRuntimeError::NoActiveWindow)?;
            let window = self
                .windows
                .get(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            const CRAFTING_MENU_SLOTS: usize = 46;
            let actual_slots = window.container.slots.len();
            if actual_slots != CRAFTING_MENU_SLOTS {
                return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                    inventory_type: window.inventory_type.unwrap_or(-1),
                    expected_slots: CRAFTING_MENU_SLOTS,
                    actual_slots,
                });
            }

            let before_slots = window.container.slots.clone();
            let current_grid = before_slots[1..10].to_vec();
            let current_output = before_slots[0].clone();
            let current_cursor = window.container.cursor.clone();
            let plan = context.recipes.plan_crafting_result_quick_move(
                &current_grid,
                &current_output,
                &self.player_inventory_snapshot(),
                usize::from(selected_hotbar_slot),
            )?;

            let mut predicted = self.clone();
            for (inventory_index, stack) in plan.player_inventory.iter().enumerate() {
                predicted.player.slots[player_inventory_window_zero_slot(inventory_index)] =
                    stack.clone();
            }

            {
                let predicted_window = predicted
                    .windows
                    .get_mut(&window_id)
                    .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
                predicted_window.container.slots[0] = plan.next_output;
                predicted_window.container.slots[1..10].clone_from_slice(&plan.crafting_grid);

                let tail_base = predicted_window
                    .container
                    .slots
                    .len()
                    .checked_sub(PLAYER_TAIL_SLOTS)
                    .ok_or(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: predicted_window.inventory_type.unwrap_or(-1),
                        expected_slots: CRAFTING_MENU_SLOTS,
                        actual_slots: predicted_window.container.slots.len(),
                    })?;
                for (inventory_index, stack) in plan.player_inventory.iter().take(36).enumerate() {
                    let window_slot = active_window_slot(inventory_index, Some(tail_base))
                        .expect("the 36 PlayerInventory main and hotbar slots are visible");
                    predicted_window.container.slots[window_slot] = stack.clone();
                }
                // These are authoritative side effects of vanilla's
                // partial-result and crafting-remainder insertion paths.
                predicted_window
                    .container
                    .pending_drops
                    .extend(plan.world_drops);
            }

            predicted.cursor = current_cursor;
            predicted.sync_cursor_to_windows();

            let predicted_window = predicted
                .windows
                .get(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            let changed_slots = before_slots
                .iter()
                .zip(&predicted_window.container.slots)
                .enumerate()
                .filter(|(_, (before, after))| before != after)
                .map(|(index, (_, after))| ChangedSlot {
                    slot: index as i16,
                    stack: after.clone(),
                })
                .collect();
            let packet = ClickPacket {
                sync_id: predicted_window.container.sync_id,
                revision: predicted_window.container.revision,
                slot,
                button,
                action,
                changed_slots,
                cursor: predicted_window.container.cursor.clone(),
            };
            return Ok((predicted, packet));
        }

        // CraftingResultSlot has specialized vanilla pickup semantics. Do not
        // route unsupported click modes or creative actions through generic pickup.
        if action != SlotClickAction::Pickup || !matches!(button, 0 | 1) || creative {
            return Err(InventoryRuntimeError::CraftingResultPredictionUnavailable);
        }
        let selected_hotbar_slot = context
            .selected_hotbar_slot
            .ok_or(InventoryRuntimeError::MissingSelectedHotbarSlot)?;
        if selected_hotbar_slot > 8 {
            return Err(CraftingTakeError::InvalidSelectedHotbarSlot.into());
        }

        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        const CRAFTING_MENU_SLOTS: usize = 46;
        let actual_slots = window.container.slots.len();
        if actual_slots != CRAFTING_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: CRAFTING_MENU_SLOTS,
                actual_slots,
            });
        }

        let before_slots = window.container.slots.clone();
        let current_grid = before_slots[1..10].to_vec();
        let current_output = before_slots[0].clone();
        let current_cursor = window.container.cursor.clone();
        let plan = context.recipes.plan_crafting_result_take(
            &current_grid,
            &current_output,
            &current_cursor,
            &self.player_inventory_snapshot(),
            usize::from(selected_hotbar_slot),
            if button == 0 {
                CraftingTakeButton::Left
            } else {
                CraftingTakeButton::Right
            },
        )?;

        let Some(plan) = plan else {
            // Vanilla still sends the click even when the cursor cannot accept
            // the result. Its predicted item state is an exact no-op.
            return Ok((
                self.clone(),
                ClickPacket {
                    sync_id: window.container.sync_id,
                    revision: window.container.revision,
                    slot,
                    button,
                    action,
                    changed_slots: Vec::new(),
                    cursor: current_cursor,
                },
            ));
        };

        // After onTakeItem consumes the ingredients, the screen handler
        // recalculates its result slot from the new grid. Refuse ambiguity
        // rather than retaining a stale result or inventing a recipe choice.
        if !context
            .recipes
            .crafting_grid_prediction_safe(&plan.crafting_grid)
        {
            return Err(CraftingTakeError::RecipeMatchUnavailable.into());
        }
        let next_output = match context
            .recipes
            .matching_crafting_recipes(&plan.crafting_grid)
            .as_slice()
        {
            [] => ItemStack::empty(),
            [recipe] => recipe.result().clone(),
            _ => return Err(CraftingTakeError::RecipeMatchUnavailable.into()),
        };

        let mut predicted = self.clone();
        for (inventory_index, stack) in plan.player_inventory.iter().enumerate() {
            predicted.player.slots[player_inventory_window_zero_slot(inventory_index)] =
                stack.clone();
        }

        {
            let predicted_window = predicted
                .windows
                .get_mut(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            predicted_window.container.slots[0] = next_output;
            predicted_window.container.slots[1..10].clone_from_slice(&plan.crafting_grid);

            let tail_base = predicted_window
                .container
                .slots
                .len()
                .checked_sub(PLAYER_TAIL_SLOTS)
                .ok_or(InventoryRuntimeError::InvalidQuickMoveLayout {
                    inventory_type: predicted_window.inventory_type.unwrap_or(-1),
                    expected_slots: CRAFTING_MENU_SLOTS,
                    actual_slots: predicted_window.container.slots.len(),
                })?;
            for (inventory_index, stack) in plan.player_inventory.iter().take(36).enumerate() {
                let window_slot = active_window_slot(inventory_index, Some(tail_base))
                    .expect("the 36 PlayerInventory main and hotbar slots are visible");
                predicted_window.container.slots[window_slot] = stack.clone();
            }
        }

        predicted.cursor = plan.cursor.clone();
        predicted.player.cursor = plan.cursor;
        predicted.sync_cursor_to_windows();

        let predicted_window = predicted
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        let changed_slots = before_slots
            .iter()
            .zip(&predicted_window.container.slots)
            .enumerate()
            .filter(|(_, (before, after))| before != after)
            .map(|(index, (_, after))| ChangedSlot {
                slot: index as i16,
                stack: after.clone(),
            })
            .collect();
        let packet = ClickPacket {
            sync_id: predicted_window.container.sync_id,
            revision: predicted_window.container.revision,
            slot,
            button,
            action,
            changed_slots,
            cursor: predicted_window.container.cursor.clone(),
        };

        Ok((predicted, packet))
    }

    /// Predict a click against the currently visible container and build
    /// the exact Click Container payload for protocol 767.
    ///
    /// The active screen's trailing player-inventory slots and the canonical
    /// player inventory are mirrored after prediction. Swap actions mutate a
    /// separate vanilla PlayerInventory-indexed array, so their changed slots
    /// are explicitly folded back into the Click Container changed-slot list.
    pub fn click(
        &mut self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        quick_move_targets: &[usize],
    ) -> Result<ClickPacket, InventoryRuntimeError> {
        // MerchantScreenHandler.canInsertIntoSlot returns false for every
        // slot. Vanilla therefore rejects all Quick Craft drag stages on this
        // menu, even though ordinary left/right pickup into trade inputs works.
        // Preserve the wire clicks but keep local prediction a strict no-op.
        if action == SlotClickAction::QuickCraft
            && let Some(window_id) = self.opened_window
            && let Some(window) = self.windows.get(&window_id)
            && window.inventory_type_key.as_deref() == Some("minecraft:merchant")
        {
            return Ok(ClickPacket {
                sync_id: window.container.sync_id,
                revision: window.container.revision,
                slot,
                button,
                action,
                changed_slots: Vec::new(),
                cursor: window.container.cursor.clone(),
            });
        }

        if let Some(window_id) = self.opened_window
            && let Some(window) = self.windows.get(&window_id)
            && window.inventory_type_key.as_deref() == Some("minecraft:crafting")
            && slot == 0
            && window
                .container
                .slots
                .first()
                .is_some_and(|stack| !stack.is_empty())
        {
            return Err(InventoryRuntimeError::CraftingResultPredictionUnavailable);
        }

        let mut player_inventory = self.player_inventory_snapshot();
        let before = player_inventory.clone();
        let active_window = self.opened_window;
        let throw_before = (action == SlotClickAction::Throw)
            .then(|| self.slot_for_sync(active_window.unwrap_or(0), slot))
            .flatten()
            .filter(|stack| !stack.is_empty());

        let mut packet = if let Some(window_id) = active_window {
            let window = self
                .windows
                .get_mut(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            window.container.click(
                slot,
                button,
                action,
                creative,
                &mut player_inventory,
                quick_move_targets,
            )?
        } else {
            self.player.click(
                slot,
                button,
                action,
                creative,
                &mut player_inventory,
                quick_move_targets,
            )?
        };

        let mut changed_slots: BTreeMap<i16, ItemStack> = packet
            .changed_slots
            .into_iter()
            .map(|entry| (entry.slot, entry.stack))
            .collect();

        if let Some(window_id) = active_window {
            let window = self
                .windows
                .get_mut(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            let total = window.container.slots.len();
            // Option::then_some evaluates its argument eagerly. Use checked_sub
            // so one-slot handlers (Lectern) do not underflow before yielding None.
            let tail_base = total.checked_sub(PLAYER_TAIL_SLOTS);

            for inventory_index in 0..41 {
                let player_slot = player_inventory_window_zero_slot(inventory_index);
                if before[inventory_index] != player_inventory[inventory_index] {
                    // Swap actions change the auxiliary PlayerInventory array.
                    // Reflect those changes into both visible copies.
                    let stack = player_inventory[inventory_index].clone();
                    if let Some(window_slot) = active_window_slot(inventory_index, tail_base)
                        && let Some(target) = window.container.slots.get_mut(window_slot)
                    {
                        *target = stack.clone();
                        changed_slots.insert(window_slot as i16, stack.clone());
                    }
                    if let Some(target) = self.player.slots.get_mut(player_slot) {
                        *target = stack;
                    }
                } else if let Some(window_slot) = active_window_slot(inventory_index, tail_base)
                    && let Some(stack) = window.container.slots.get(window_slot).cloned()
                {
                    // Pickup / quick-move / throw actions mutate the screen
                    // handler slots. Those slots are authoritative for the
                    // player-inventory tail while a container is open.
                    player_inventory[inventory_index] = stack.clone();
                    if let Some(target) = self.player.slots.get_mut(player_slot) {
                        *target = stack;
                    }
                } else {
                    // Armor and offhand are absent from non-player screens.
                    // They remain sourced from the canonical player window.
                }
            }
            self.cursor = window.container.cursor.clone();
        } else {
            for inventory_index in 0..41 {
                let player_slot = player_inventory_window_zero_slot(inventory_index);
                if before[inventory_index] != player_inventory[inventory_index] {
                    let stack = player_inventory[inventory_index].clone();
                    if let Some(target) = self.player.slots.get_mut(player_slot) {
                        *target = stack.clone();
                    }
                    changed_slots.insert(player_slot as i16, stack);
                } else if let Some(stack) = self.player.slots.get(player_slot).cloned() {
                    // The player screen itself is authoritative for ordinary
                    // pickup/quick-move changes to its visible slots.
                    player_inventory[inventory_index] = stack;
                }
            }
            self.cursor = self.player.cursor.clone();
        }

        if let Some(mut before_stack) = throw_before {
            let after_count = changed_slots.get(&slot).map_or(0, |stack| stack.count);
            let dropped_count = before_stack.count.saturating_sub(after_count);
            if dropped_count > 0 {
                before_stack.count = dropped_count;
                if let Some(window_id) = active_window {
                    if let Some(window) = self.windows.get_mut(&window_id) {
                        window.container.pending_drops.push(before_stack);
                    }
                } else {
                    self.player.pending_drops.push(before_stack);
                }
            }
        }

        packet.changed_slots = changed_slots
            .into_iter()
            .map(|(slot, stack)| ChangedSlot { slot, stack })
            .collect();
        packet.cursor = self.cursor.clone();
        self.sync_cursor_to_windows();
        Ok(packet)
    }

    fn player_inventory_snapshot(&self) -> Vec<ItemStack> {
        (0..41)
            .map(|index| {
                self.player
                    .slots
                    .get(player_inventory_window_zero_slot(index))
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    fn apply_window_items(
        &mut self,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let window_id = read_u8(data, "windowId")?;
        // A Set Container Content packet for window 0 may arrive at any time.
        // Nonzero windows are accepted only for the currently open screen.
        if window_id != 0 && self.opened_window != Some(window_id) {
            return Ok(InventoryUpdate::Ignored);
        }
        let revision = read_i32(data, "stateId")?;
        let values = data
            .get("items")
            .and_then(Value::as_array)
            .ok_or(InventoryRuntimeError::InvalidField("items"))?;
        if window_id == 0 {
            if values.len() != PLAYER_INVENTORY_SLOTS {
                return Err(InventoryRuntimeError::InvalidSlotCount {
                    window_id: 0,
                    expected: PLAYER_INVENTORY_SLOTS,
                    actual: values.len(),
                });
            }
        } else if let Some(existing) = self.windows.get(&window_id)
            && !existing.container.slots.is_empty()
            && existing.container.slots.len() != values.len()
        {
            return Err(InventoryRuntimeError::InvalidSlotCount {
                window_id: i32::from(window_id),
                expected: existing.container.slots.len(),
                actual: values.len(),
            });
        }
        let stacks = values
            .iter()
            .map(ItemStack::from_wire)
            .collect::<Result<Vec<_>, _>>()?;
        let cursor = ItemStack::from_wire(
            data.get("carriedItem")
                .ok_or(InventoryRuntimeError::InvalidField("carriedItem"))?,
        )?;
        let count = stacks.len();

        let current_revision = if window_id == 0 {
            Some(self.player.revision)
        } else {
            self.windows
                .get(&window_id)
                .map(|window| window.container.revision)
        };
        if current_revision.is_some_and(|current| revision_is_stale(revision, current)) {
            return Ok(InventoryUpdate::Ignored);
        }
        self.observe_full_sync(window_id, revision, &stacks, &cursor);

        if window_id == 0 {
            self.player
                .apply_full_sync(revision, stacks, cursor.clone());
            self.player_inventory_synced = true;
            self.cursor = cursor;
            self.sync_cursor_to_windows();
            if let Some(active_window) = self.opened_window {
                self.sync_window_tail_from_player(active_window);
            }
            Ok(InventoryUpdate::PlayerInventorySynced { slots: count })
        } else {
            let window = self
                .windows
                .entry(window_id)
                .or_insert_with(|| InventoryWindow {
                    inventory_type: None,
                    inventory_type_key: None,
                    title: None,
                    properties: BTreeMap::new(),
                    container: ContainerState::new(window_id, revision, count),
                });
            window
                .container
                .apply_full_sync(revision, stacks, cursor.clone());
            Self::configure_handler_slot_rules(window)?;
            self.cursor = cursor;
            self.sync_cursor_to_windows();
            self.sync_player_tail(window_id);
            Ok(InventoryUpdate::WindowSynced {
                window_id,
                slots: count,
            })
        }
    }

    fn apply_window_property(
        &mut self,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let window_id = read_u8(data, "windowId")?;
        if self.opened_window != Some(window_id) {
            return Ok(InventoryUpdate::Ignored);
        }
        let property = read_i16(data, "property")?;
        let value = read_i16(data, "value")?;
        let window = self
            .windows
            .get_mut(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() == Some("minecraft:crafter_3x3") {
            if !(0..=9).contains(&property) {
                return Err(InventoryRuntimeError::InvalidField(
                    "crafter property index",
                ));
            }
            if value != 0 && value != 1 {
                return Err(InventoryRuntimeError::InvalidField(
                    "crafter property value",
                ));
            }
        }
        window.properties.insert(property, value);
        if window.inventory_type_key.as_deref() == Some("minecraft:crafter_3x3")
            && (0..9).contains(&property)
            && let Some(rule) = window.container.rules.get_mut(property as usize)
        {
            rule.can_insert = value == 0;
        }
        Ok(InventoryUpdate::WindowPropertyChanged {
            window_id,
            property,
            value,
        })
    }

    fn apply_set_slot(&mut self, data: &Value) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let raw_window_id = read_i32(data, "windowId")?;
        let revision = read_i32(data, "stateId")?;
        let slot = read_i16(data, "slot")?;
        let stack = ItemStack::from_wire(
            data.get("item")
                .ok_or(InventoryRuntimeError::InvalidField("item"))?,
        )?;

        if raw_window_id == CARRIED_ITEM_SYNC_ID {
            // Vanilla ignores stateId and slot for this special sync ID.
            self.observe_server_cursor(&stack);
            self.cursor = stack;
            self.sync_cursor_to_windows();
            return Ok(InventoryUpdate::CursorChanged);
        }
        if raw_window_id == PLAYER_INVENTORY_SYNC_ID {
            // This path addresses PlayerInventory indices (0..=40), not the
            // visible player-screen slot indices. Its stateId is intentionally
            // ignored: it is not part of any ScreenHandler revision stream.
            let inventory_index = usize::try_from(slot)
                .ok()
                .filter(|index| *index < PLAYER_INVENTORY_SIZE)
                .ok_or(InventoryRuntimeError::InvalidPlayerInventorySlot(slot))?;
            let player_screen_slot = player_inventory_window_zero_slot(inventory_index);
            self.observe_player_inventory_slot(inventory_index, &stack);
            self.player.slots[player_screen_slot] = stack;
            if let Some(active_window) = self.opened_window {
                self.sync_window_slot_from_player_slot(active_window, player_screen_slot);
            }
            return Ok(InventoryUpdate::SlotChanged {
                window_id: PLAYER_INVENTORY_SYNC_ID,
                slot,
            });
        }
        let window_id = u8::try_from(raw_window_id)
            .map_err(|_| InventoryRuntimeError::InvalidWindowId(raw_window_id))?;

        if window_id == 0 {
            let slot_index = usize::try_from(slot)
                .ok()
                .filter(|index| *index < self.player.slots.len())
                .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                    window_id: 0,
                    slot,
                    slot_count: self.player.slots.len(),
                })?;
            // While another screen is open, only the hotbar and offhand
            // exceptions may update the player inventory directly.
            if self.opened_window.is_some() && !(36..=45).contains(&slot) {
                return Ok(InventoryUpdate::Ignored);
            }
            debug_assert_eq!(slot_index, slot as usize);
            if revision_is_stale(revision, self.player.revision) {
                return Ok(InventoryUpdate::Ignored);
            }
            if self.opened_window.is_none() {
                self.observe_server_slot(0, revision, slot, &stack);
            }
            self.player.apply_server_slot(revision, slot, stack);
            if (36..=44).contains(&slot)
                && let Some(active_window) = self.opened_window
            {
                self.sync_window_slot_from_player_slot(active_window, slot as usize);
            }
        } else {
            if self.opened_window != Some(window_id) {
                return Ok(InventoryUpdate::Ignored);
            }
            let window = self
                .windows
                .get_mut(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            let slot_count = window.container.slots.len();
            if revision_is_stale(revision, window.container.revision) {
                return Ok(InventoryUpdate::Ignored);
            }
            let slot_index = usize::try_from(slot)
                .ok()
                .filter(|index| *index < slot_count)
                .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                    window_id: i32::from(window_id),
                    slot,
                    slot_count,
                })?;
            debug_assert_eq!(slot_index, slot as usize);
            self.observe_server_slot(window_id, revision, slot, &stack);
            // The reconciliation path may roll back unrelated speculative slots.
            let window = self
                .windows
                .get_mut(&window_id)
                .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
            window.container.apply_server_slot(revision, slot, stack);
            if let Ok(index) = usize::try_from(slot) {
                self.sync_player_slot_from_window(window_id, index);
            }
        }

        Ok(InventoryUpdate::SlotChanged {
            window_id: raw_window_id,
            slot,
        })
    }

    fn apply_open_window(
        &mut self,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let window_id = read_u8(data, "windowId")?;
        let inventory_type = read_i32(data, "inventoryType")?;
        let title = data.get("windowTitle").cloned();
        // Opening a replacement ScreenHandler invalidates outstanding actions
        // from the previous menu. Restore unconfirmed predictions before
        // dropping its slot view.
        self.invalidate_for_window_change(
            InventoryActionResolution::Invalidated,
            InventoryActionInvalidation::WindowReplaced,
        );
        // Vanilla has a single active screen handler. Do not retain old
        // containers after a replacement screen is opened.
        self.windows.clear();
        self.windows.insert(
            window_id,
            InventoryWindow {
                inventory_type: Some(inventory_type),
                inventory_type_key: vanilla_1_21_1_menu_key(inventory_type).map(str::to_owned),
                title,
                properties: BTreeMap::new(),
                container: ContainerState::new(window_id, 0, 0),
            },
        );
        self.opened_window = Some(window_id);
        Ok(InventoryUpdate::WindowOpened { window_id })
    }

    fn apply_open_horse_window(
        &mut self,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let window_id = read_u8(data, "windowId")?;
        let horse_slots = read_usize(data, "nbSlots")?;
        let total_slots = horse_slots.saturating_add(PLAYER_TAIL_SLOTS);
        self.invalidate_for_window_change(
            InventoryActionResolution::Invalidated,
            InventoryActionInvalidation::WindowReplaced,
        );
        self.windows.clear();
        self.windows.insert(
            window_id,
            InventoryWindow {
                inventory_type: None,
                inventory_type_key: None,
                title: None,
                properties: BTreeMap::new(),
                container: ContainerState::new(window_id, 0, total_slots),
            },
        );
        self.opened_window = Some(window_id);
        Ok(InventoryUpdate::WindowOpened { window_id })
    }

    fn apply_close_window(
        &mut self,
        data: &Value,
    ) -> Result<InventoryUpdate, InventoryRuntimeError> {
        let window_id = read_u8(data, "windowId")?;
        let closes_active_window = self.opened_window == Some(window_id);
        if closes_active_window {
            self.invalidate_for_window_change(
                InventoryActionResolution::Invalidated,
                InventoryActionInvalidation::WindowClosed,
            );
        }
        let had_window = if let Some(mut window) = self.windows.remove(&window_id) {
            window.container.close();
            true
        } else {
            false
        };

        // A delayed/duplicate close for an old window must not erase the
        // carried stack belonging to a newer active ScreenHandler.
        if closes_active_window {
            self.opened_window = None;
            self.cursor = ItemStack::empty();
            self.player.cursor = ItemStack::empty();
        } else if !had_window {
            return Ok(InventoryUpdate::Ignored);
        }

        Ok(InventoryUpdate::WindowClosed { window_id })
    }

    /// Mirror the final 36 slots of an open window into the canonical player
    /// inventory slots 9..35 and 36..44. Armor/offhand remain window-0-only.
    fn sync_player_tail(&mut self, window_id: u8) {
        let Some(window) = self.windows.get(&window_id) else {
            return;
        };
        let total = window.container.slots.len();
        if total < PLAYER_TAIL_SLOTS {
            return;
        }
        let base = total - PLAYER_TAIL_SLOTS;
        for offset in 0..PLAYER_TAIL_SLOTS {
            let Some(stack) = window.container.slots.get(base + offset).cloned() else {
                continue;
            };
            let player_slot = if offset < PLAYER_MAIN_SLOTS {
                PLAYER_MAIN_BASE + offset
            } else {
                PLAYER_HOTBAR_BASE + (offset - PLAYER_MAIN_SLOTS)
            };
            // The active container and player inventory are distinct
            // ScreenHandlers with independent revision counters. Mirroring
            // contents must not copy the active container's revision.
            if let Some(target) = self.player.slots.get_mut(player_slot) {
                *target = stack;
            }
        }
    }

    /// Keep the cursor stack identical across the top-level view and every
    /// currently relevant ContainerState used for click prediction.
    fn sync_cursor_to_windows(&mut self) {
        self.player.cursor = self.cursor.clone();
        if let Some(window_id) = self.opened_window
            && let Some(window) = self.windows.get_mut(&window_id)
        {
            window.container.cursor = self.cursor.clone();
        }
    }

    /// Mirror player main-inventory and hotbar stacks into the active window's
    /// trailing 36 slots. Do not copy state IDs: those belong to each handler.
    fn sync_window_tail_from_player(&mut self, window_id: u8) {
        let player_slots = &self.player.slots;
        let Some(window) = self.windows.get_mut(&window_id) else {
            return;
        };
        let total = window.container.slots.len();
        if total < PLAYER_TAIL_SLOTS {
            return;
        }
        let base = total - PLAYER_TAIL_SLOTS;
        for offset in 0..PLAYER_TAIL_SLOTS {
            let player_slot = if offset < PLAYER_MAIN_SLOTS {
                PLAYER_MAIN_BASE + offset
            } else {
                PLAYER_HOTBAR_BASE + (offset - PLAYER_MAIN_SLOTS)
            };
            if let (Some(source), Some(target)) = (
                player_slots.get(player_slot),
                window.container.slots.get_mut(base + offset),
            ) {
                *target = source.clone();
            }
        }
    }

    /// Mirror a player-window main-inventory or hotbar slot into the active
    /// screen's trailing 36-slot player-inventory section. Armor/offhand are
    /// not present in that section.
    fn sync_window_slot_from_player_slot(&mut self, window_id: u8, player_slot: usize) {
        let offset = match player_slot {
            PLAYER_MAIN_BASE..=35 => player_slot - PLAYER_MAIN_BASE,
            PLAYER_HOTBAR_BASE..=44 => PLAYER_MAIN_SLOTS + player_slot - PLAYER_HOTBAR_BASE,
            _ => return,
        };
        let Some(window) = self.windows.get_mut(&window_id) else {
            return;
        };
        let total = window.container.slots.len();
        if total < PLAYER_TAIL_SLOTS {
            return;
        }
        let base = total - PLAYER_TAIL_SLOTS;
        if let (Some(source), Some(target)) = (
            self.player.slots.get(player_slot),
            window.container.slots.get_mut(base + offset),
        ) {
            *target = source.clone();
        }
    }

    fn sync_player_slot_from_window(&mut self, window_id: u8, window_slot: usize) {
        let Some(window) = self.windows.get(&window_id) else {
            return;
        };
        let total = window.container.slots.len();
        if total < PLAYER_TAIL_SLOTS {
            return;
        }
        let base = total - PLAYER_TAIL_SLOTS;
        let Some(offset) = window_slot.checked_sub(base) else {
            return;
        };
        if offset >= PLAYER_TAIL_SLOTS {
            return;
        }
        let player_slot = if offset < PLAYER_MAIN_SLOTS {
            PLAYER_MAIN_BASE + offset
        } else {
            PLAYER_HOTBAR_BASE + (offset - PLAYER_MAIN_SLOTS)
        };
        if let Some(stack) = window.container.slots.get(window_slot).cloned()
            && let Some(target) = self.player.slots.get_mut(player_slot)
        {
            // Keep window-0 revision independent from the active window's ID.
            *target = stack;
        }
    }

    fn configure_handler_slot_rules(
        window: &mut InventoryWindow,
    ) -> Result<(), InventoryRuntimeError> {
        match window.inventory_type_key.as_deref() {
            Some("minecraft:crafting") => {
                const CRAFTING_MENU_SLOTS: usize = 46;
                let actual_slots = window.container.slots.len();
                if actual_slots != CRAFTING_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: CRAFTING_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // The result slot is not an ordinary inventory slot. Its
                // onTakeItem callback consumes recipe inputs and inserts or
                // drops recipe remainders. Until those effects are modeled,
                // keep generic click/pickup-all prediction away from slot 0.
                window.container.rules[0].can_take = false;
                window.container.rules[0].can_insert = false;
            }
            Some("minecraft:furnace")
            | Some("minecraft:blast_furnace")
            | Some("minecraft:smoker") => {
                let actual_slots = window.container.slots.len();
                if actual_slots != 39 {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: 39,
                        actual_slots,
                    });
                }
                let bucket_id = vanilla_item_id("bucket").unwrap_or(908);
                window.container.rules[0].can_insert = false;
                window.container.rules[1].can_insert = false;
                window.container.rules[1].max_count_by_item = Some((bucket_id, 1));
                window.container.rules[2].can_insert = false;
            }
            Some("minecraft:crafter_3x3") => {
                const CRAFTER_MENU_SLOTS: usize = 46;
                let actual_slots = window.container.slots.len();
                if actual_slots != CRAFTER_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: CRAFTER_MENU_SLOTS,
                        actual_slots,
                    });
                }

                // Properties 0..8 are 0=enabled / 1=disabled. Until each
                // property is received, fail closed and do not predict insertion.
                for slot in 0..9 {
                    window.container.rules[slot].can_insert =
                        window.properties.get(&(slot as i16)) == Some(&0);
                }

                // Slot 45 rejects ordinary pickup and insertion, but Vanilla's
                // CrafterScreenHandler.quickMove still routes it into input slots 0..8.
                window.container.rules[45].can_take = false;
                window.container.rules[45].can_quick_move = true;
                window.container.rules[45].can_insert = false;
            }
            Some("minecraft:beacon") => {
                const BEACON_MENU_SLOTS: usize = 37;
                let actual_slots = window.container.slots.len();
                if actual_slots != BEACON_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: BEACON_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // PaymentSlot accepts only the synchronized beacon payment tag
                // and holds one item. It stays closed until tag data is known.
                window.container.rules[0].can_insert = false;
                window.container.rules[0].max_count = 1;
            }
            Some("minecraft:lectern") => {
                const LECTERN_MENU_SLOTS: usize = 1;
                let actual_slots = window.container.slots.len();
                if actual_slots != LECTERN_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: LECTERN_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // LecternInventory.isValid is always false and its backing
                // slot is server-owned. The book can be taken by a normal click,
                // but cannot be inserted through the screen handler.
                window.container.rules[0].can_insert = false;
                window.container.rules[0].max_count = 1;
            }
            Some("minecraft:enchantment") => {
                const ENCHANTMENT_MENU_SLOTS: usize = 38;
                let actual_slots = window.container.slots.len();
                if actual_slots != ENCHANTMENT_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: ENCHANTMENT_MENU_SLOTS,
                        actual_slots,
                    });
                }
                let lapis_id = vanilla_item_id("lapis_lazuli")
                    .expect("Vanilla 1.21.1 item catalog must contain lapis lazuli");
                // EnchantmentScreenHandler adds a normal item slot capped at
                // one, followed by a lapis-only slot.
                window.container.rules[0].max_count = 1;
                window.container.rules[1].allowed_item_ids =
                    Some(Arc::new(HashSet::from([lapis_id])));
            }
            Some("minecraft:brewing_stand") => {
                const BREWING_STAND_MENU_SLOTS: usize = 41;
                let actual_slots = window.container.slots.len();
                if actual_slots != BREWING_STAND_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: BREWING_STAND_MENU_SLOTS,
                        actual_slots,
                    });
                }

                let potion_items = Arc::new(HashSet::from([
                    vanilla_item_id("potion").expect("Vanilla potion item must be cataloged"),
                    vanilla_item_id("splash_potion")
                        .expect("Vanilla splash potion item must be cataloged"),
                    vanilla_item_id("lingering_potion")
                        .expect("Vanilla lingering potion item must be cataloged"),
                    vanilla_item_id("glass_bottle")
                        .expect("Vanilla glass bottle item must be cataloged"),
                ]));
                let brewing_ingredients = Arc::new(vanilla_brewing_ingredient_item_ids().clone());
                let blaze_powder = vanilla_item_id("blaze_powder")
                    .expect("Vanilla blaze powder item must be cataloged");

                // PotionSlot accepts potion variants and glass bottles, one per
                // stand slot. IngredientSlot is backed by the pinned Vanilla
                // BrewingRecipeRegistry.registerDefaults list. FuelSlot accepts
                // blaze powder; it is also a valid brewing ingredient.
                for rule in window.container.rules.iter_mut().take(3) {
                    rule.max_count = 1;
                    rule.allowed_item_ids = Some(Arc::clone(&potion_items));
                }
                window.container.rules[3].allowed_item_ids = Some(Arc::clone(&brewing_ingredients));
                window.container.rules[4].allowed_item_ids =
                    Some(Arc::new(HashSet::from([blaze_powder])));
            }
            Some("minecraft:cartography_table") => {
                const CARTOGRAPHY_MENU_SLOTS: usize = 39;
                let actual_slots = window.container.slots.len();
                if actual_slots != CARTOGRAPHY_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: CARTOGRAPHY_MENU_SLOTS,
                        actual_slots,
                    });
                }

                // MapSlot only accepts FilledMapItem; MaterialSlot accepts
                // Paper, MapItem, or GlassPane. Result metadata depends on the
                // live map state and is kept server-authoritative.
                window.container.rules[0].allowed_item_ids = Some(Arc::new(HashSet::from([
                    vanilla_cartography_filled_map_item_id(),
                ])));
                window.container.rules[1].allowed_item_ids =
                    Some(Arc::new(vanilla_cartography_material_item_ids().clone()));
                window.container.rules[2].can_take = false;
                window.container.rules[2].can_insert = false;
            }
            Some("minecraft:loom") => {
                const LOOM_MENU_SLOTS: usize = 40;
                let actual_slots = window.container.slots.len();
                if actual_slots != LOOM_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: LOOM_MENU_SLOTS,
                        actual_slots,
                    });
                }

                // BannerSlot, DyeSlot and PatternSlot delegate to concrete
                // item classes. The pinned Vanilla catalog has 16 banners,
                // 16 dyes and 8 banner-pattern item forms.
                window.container.rules[0].allowed_item_ids =
                    Some(Arc::new(vanilla_loom_banner_item_ids().clone()));
                window.container.rules[1].allowed_item_ids =
                    Some(Arc::new(vanilla_loom_dye_item_ids().clone()));
                window.container.rules[2].allowed_item_ids =
                    Some(Arc::new(vanilla_loom_pattern_item_ids().clone()));

                // The result embeds a BannerPatterns component and onTakeItem
                // consumes one banner and one dye. The authoritative output
                // depends on selected pattern state and server recipe registry.
                window.container.rules[3].can_take = false;
                window.container.rules[3].can_insert = false;
            }
            Some("minecraft:merchant") => {
                const MERCHANT_MENU_SLOTS: usize = 39;
                let actual_slots = window.container.slots.len();
                if actual_slots != MERCHANT_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: MERCHANT_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // TradeOutputSlot validity, trade uses, input consumption and
                // merchant XP are calculated by the server. Keep output clicks
                // server-authoritative instead of predicting a fabricated trade.
                window.container.rules[2].can_take = false;
                window.container.rules[2].can_insert = false;
            }
            Some("minecraft:stonecutter") => {
                const STONECUTTER_MENU_SLOTS: usize = 38;
                let actual_slots = window.container.slots.len();
                if actual_slots != STONECUTTER_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: STONECUTTER_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // Stonecutter output slot 1 runs recipe-unlock, input-consume,
                // and result-refresh callbacks on take. Keep it server-owned.
                window.container.rules[1].can_take = false;
                window.container.rules[1].can_insert = false;
            }
            Some("minecraft:anvil") => {
                const ANVIL_MENU_SLOTS: usize = 39;
                let actual_slots = window.container.slots.len();
                if actual_slots != ANVIL_MENU_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: ANVIL_MENU_SLOTS,
                        actual_slots,
                    });
                }
                // The forging output depends on server-computed repair/name/enchantment
                // state and an XP/creative-mode gate. Do not locally consume the
                // inputs or invent an output; still allow the original click packet
                // to reach the server and let authoritative slot updates reconcile it.
                window.container.rules[2].can_take = false;
                window.container.rules[2].can_insert = false;
            }
            Some("minecraft:shulker_box") => {
                const SHULKER_BOX_SLOTS: usize = 27;
                const TOTAL_SLOTS: usize = SHULKER_BOX_SLOTS + PLAYER_TAIL_SLOTS;
                let actual_slots = window.container.slots.len();
                if actual_slots != TOTAL_SLOTS {
                    return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                        inventory_type: window.inventory_type.unwrap_or(-1),
                        expected_slots: TOTAL_SLOTS,
                        actual_slots,
                    });
                }
                // ShulkerBoxSlot.canInsert delegates to Item.canBeNested().
                // The pinned Vanilla catalog has 17 ShulkerBoxBlock item forms.
                let blocked = Arc::new(vanilla_shulker_box_item_ids().clone());
                for rule in window.container.rules.iter_mut().take(SHULKER_BOX_SLOTS) {
                    rule.blocked_item_ids = Some(Arc::clone(&blocked));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Apply synchronized recipe and fuel allowlists to the active Furnace slot rules.
    ///
    /// Both special slots fail closed until their backing knowledge is ready:
    /// input slot 0 accepts only items present in the active cooking recipe set;
    /// fuel slot 1 accepts only synchronized fuels plus the Vanilla empty bucket.
    /// Output slot 2 remains take-only.
    pub fn set_furnace_slot_rules(
        &mut self,
        cooking_inputs: Option<&HashSet<i32>>,
        fuel_items: Option<&HashSet<i32>>,
    ) {
        let Some(window_id) = self.opened_window else {
            return;
        };
        let Some(window) = self.windows.get_mut(&window_id) else {
            return;
        };
        if !matches!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:furnace") | Some("minecraft:blast_furnace") | Some("minecraft:smoker")
        ) || window.container.rules.len() != 39
        {
            return;
        }

        let input_rule = &mut window.container.rules[0];
        input_rule.can_insert = cooking_inputs.is_some();
        input_rule.allowed_item_ids = cooking_inputs.map(|items| Arc::new(items.clone()));

        let fuel_rule = &mut window.container.rules[1];
        fuel_rule.can_insert = fuel_items.is_some();
        fuel_rule.allowed_item_ids = fuel_items.map(|items| {
            let mut allowed = items.clone();
            allowed.insert(vanilla_item_id("bucket").unwrap_or(908));
            Arc::new(allowed)
        });
    }

    /// Apply the synchronized minecraft:beacon_payment_items allowlist to
    /// the active Beacon payment slot. Missing tag data fails closed.
    pub fn set_beacon_slot_rules(&mut self, payment_items: Option<&[i32]>) {
        let Some(window_id) = self.opened_window else {
            return;
        };
        let Some(window) = self.windows.get_mut(&window_id) else {
            return;
        };
        if window.inventory_type_key.as_deref() != Some("minecraft:beacon")
            || window.container.rules.len() != 37
        {
            return;
        }

        let payment_rule = &mut window.container.rules[0];
        payment_rule.can_insert = payment_items.is_some();
        payment_rule.max_count = 1;
        payment_rule.allowed_item_ids =
            payment_items.map(|items| Arc::new(items.iter().copied().collect::<HashSet<_>>()));
    }

    /// Return the active window ID without exposing mutable window ownership.
    pub fn opened_window_id(&self) -> Option<u8> {
        self.opened_window
    }

    /// Furnace-family route matching AbstractFurnaceScreenHandler.quickMove.
    ///
    /// The caller supplies recipe/fuel classification from synchronized server
    /// data. Input slot 0 and fuel slot 1 go to the player inventory in forward
    /// order; output slot 2 goes in reverse order. Player sources prioritize
    /// smeltable input, then fuel, then the opposite player-inventory section.
    pub fn furnace_quick_move_targets(
        &self,
        source_slot: i16,
        is_smeltable: bool,
        is_fuel: bool,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if !matches!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:furnace") | Some("minecraft:blast_furnace") | Some("minecraft:smoker")
        ) {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        let actual_slots = window.container.slots.len();
        if actual_slots != 39 {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: 39,
                actual_slots,
            });
        }
        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;

        match source_index {
            0 | 1 => Ok((3..39).collect()),
            2 => Ok((3..39).rev().collect()),
            3..=38 if is_smeltable => Ok(vec![0]),
            3..=38 if is_fuel => Ok(vec![1]),
            3..=29 => Ok((30..39).collect()),
            30..=38 => Ok((3..30).collect()),
            _ => unreachable!("source index was already bounded to 0..38"),
        }
    }

    /// Select a quick-move route using the server-resolved screen-handler key.
    /// Unknown custom handlers are rejected rather than assigned generic rules.
    pub fn quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;

        if let Some(key) = window.inventory_type_key.as_deref() {
            if key == "minecraft:crafting" {
                return self.crafting_quick_move_targets(source_slot);
            }
            if key == "minecraft:enchantment" {
                return self.enchantment_quick_move_targets(source_slot);
            }
            if key == "minecraft:anvil" {
                return self.anvil_quick_move_targets(source_slot);
            }
            if key == "minecraft:brewing_stand" {
                return self.brewing_stand_quick_move_targets(source_slot);
            }
            if key == "minecraft:merchant" {
                return self.merchant_quick_move_targets(source_slot);
            }
            if key == "minecraft:loom" {
                return self.loom_quick_move_targets(source_slot);
            }
            if key == "minecraft:cartography_table" {
                return self.cartography_quick_move_targets(source_slot);
            }
            if key == "minecraft:lectern" {
                return self.lectern_quick_move_targets(source_slot);
            }
            if key == "minecraft:beacon" {
                return self.beacon_quick_move_targets(source_slot, None);
            }
            if key == "minecraft:crafter_3x3" {
                return self.crafter_quick_move_targets(source_slot);
            }
            let own_slots = match key {
                "minecraft:generic_9x1" => 9,
                "minecraft:generic_9x2" => 18,
                "minecraft:generic_9x3" => 27,
                "minecraft:generic_9x4" => 36,
                "minecraft:generic_9x5" => 45,
                "minecraft:generic_9x6" => 54,
                "minecraft:generic_3x3" => 9,
                "minecraft:hopper" => 5,
                "minecraft:shulker_box" => 27,
                "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker" => {
                    return Err(InventoryRuntimeError::FurnaceKnowledgeUnavailable);
                }
                _ => {
                    return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                        window.inventory_type,
                    ));
                }
            };
            return self.quick_move_targets_for_layout(
                source_slot,
                own_slots,
                window.inventory_type.unwrap_or(-1),
            );
        }

        Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
            window.inventory_type,
        ))
    }

    /// Vanilla 1.21.1 CrafterScreenHandler.quickMove route.
    ///
    /// Crafter slots 0..8 are the input grid, slots 9..44 are the player
    /// inventory/hotbar, and slot 45 is a non-takeable result preview.
    /// The input enabled properties are required before routing a player stack
    /// into the grid; destination acceptance itself is enforced by per-slot rules.
    pub fn crafter_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:crafter_3x3") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const CRAFTER_MENU_SLOTS: usize = 46;
        let actual_slots = window.container.slots.len();
        if actual_slots != CRAFTER_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: CRAFTER_MENU_SLOTS,
                actual_slots,
            });
        }
        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        for slot in 0..9 {
            match window.properties.get(&(slot as i16)) {
                Some(0 | 1) => {}
                Some(_) => return Err(InventoryRuntimeError::InvalidField("crafter slot state")),
                None if source_index >= 9 => {
                    return Err(InventoryRuntimeError::CrafterKnowledgeUnavailable);
                }
                None => {}
            }
        }

        match source_index {
            0..=8 => Ok((9..45).rev().collect()),
            9..=44 => Ok((0..9).collect()),
            45 => Ok((0..9).collect()),
            _ => unreachable!("source index was already bounded to 0..45"),
        }
    }

    /// Vanilla 1.21.1 BeaconScreenHandler.quickMove route.
    ///
    /// The payment slot is 0; player main inventory is 1..=27 and hotbar is
    /// 28..=36. A one-item payment-tag stack goes to the payment slot only when
    /// that slot is empty. Missing synchronized tag knowledge fails closed.
    pub fn beacon_quick_move_targets(
        &self,
        source_slot: i16,
        payment_items: Option<&[i32]>,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:beacon") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const BEACON_MENU_SLOTS: usize = 37;
        let actual_slots = window.container.slots.len();
        if actual_slots != BEACON_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: BEACON_MENU_SLOTS,
                actual_slots,
            });
        }
        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        let source = &window.container.slots[source_index];
        if source.is_empty() {
            return Ok(Vec::new());
        }

        if source_index == 0 {
            return Ok((1..BEACON_MENU_SLOTS).rev().collect());
        }

        if window.container.slots[0].is_empty() && source.count == 1 {
            let payment_items =
                payment_items.ok_or(InventoryRuntimeError::BeaconPaymentKnowledgeUnavailable)?;
            if payment_items.contains(&source.item_id) {
                return Ok(vec![0]);
            }
        }

        match source_index {
            1..=27 => Ok((28..37).collect()),
            28..=36 => Ok((1..28).collect()),
            _ => unreachable!("source index was already bounded to 0..36"),
        }
    }

    /// Vanilla 1.21.1 LecternScreenHandler.quickMove route.
    ///
    /// The lectern handler owns exactly one book slot and its quickMove
    /// implementation always returns ItemStack.EMPTY. Validate the one-slot
    /// layout and source index, then intentionally return no destinations.
    pub fn lectern_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:lectern") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const LECTERN_MENU_SLOTS: usize = 1;
        let actual_slots = window.container.slots.len();
        if actual_slots != LECTERN_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: LECTERN_MENU_SLOTS,
                actual_slots,
            });
        }
        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        debug_assert_eq!(source_index, 0);
        Ok(Vec::new())
    }

    /// Vanilla 1.21.1 StonecutterScreenHandler.quickMove route.
    ///
    /// Slot 0 returns to the player tail in forward order; output slot 1
    /// returns in reverse order. Player items with a synchronized stonecutting
    /// recipe target only input slot 0; all other player items shuttle between
    /// main inventory and hotbar without falling back after a recipe-input
    /// target is rejected.
    pub fn stonecutter_quick_move_targets(
        &self,
        source_slot: i16,
        is_stonecutting_input: bool,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:stonecutter") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const STONECUTTER_MENU_SLOTS: usize = 38;
        let actual_slots = window.container.slots.len();
        if actual_slots != STONECUTTER_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: STONECUTTER_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        if window.container.slots[source_index].is_empty() {
            return Ok(Vec::new());
        }

        match source_index {
            0 => Ok((2..38).collect()),
            1 => Ok((2..38).rev().collect()),
            2..=37 if is_stonecutting_input => Ok(vec![0]),
            2..=28 => Ok((29..38).collect()),
            29..=37 => Ok((2..29).collect()),
            _ => unreachable!("source index was already bounded to 0..37"),
        }
    }

    /// Vanilla 1.21.1 ForgingScreenHandler / AnvilScreenHandler.quickMove route.
    ///
    /// Anvil slots are input 0, input 1, result 2, then the 36 player slots.
    /// Input slots return to the player inventory in forward order; the result
    /// returns in reverse order (hotbar first). Player sources try both input
    /// slots in forward order, matching getSlotFor() plus insertItem(0, 2).
    pub fn anvil_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:anvil") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const ANVIL_MENU_SLOTS: usize = 39;
        let actual_slots = window.container.slots.len();
        if actual_slots != ANVIL_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: ANVIL_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;

        match source_index {
            0 | 1 => Ok((3..39).collect()),
            2 => Ok((3..39).rev().collect()),
            3..=38 => Ok(vec![0, 1]),
            _ => unreachable!("source index was already bounded to 0..38"),
        }
    }

    /// Vanilla 1.21.1 CartographyTableScreenHandler.quickMove route.
    ///
    /// Cartography slots are filled-map input 0, material input 1, output 2,
    /// then player main inventory 3..29 and hotbar 30..38. Result creation
    /// depends on the server's map state (scale/locked status) and components.
    pub fn cartography_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:cartography_table") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const CARTOGRAPHY_MENU_SLOTS: usize = 39;
        let actual_slots = window.container.slots.len();
        if actual_slots != CARTOGRAPHY_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: CARTOGRAPHY_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        if window.container.slots[source_index].is_empty() {
            return Ok(Vec::new());
        }

        match source_index {
            0 | 1 => Ok((3..39).collect()),
            2 => Ok((3..39).rev().collect()),
            _ => {
                let source = &window.container.slots[source_index];
                if source.item_id == vanilla_cartography_filled_map_item_id() {
                    Ok(vec![0])
                } else if vanilla_cartography_material_item_ids().contains(&source.item_id) {
                    Ok(vec![1])
                } else {
                    match source_index {
                        3..=29 => Ok((30..39).collect()),
                        30..=38 => Ok((3..30).collect()),
                        _ => unreachable!("source index was already bounded to 0..38"),
                    }
                }
            }
        }
    }

    /// Vanilla 1.21.1 LoomScreenHandler.quickMove route.
    ///
    /// Loom slots are banner input 0, dye input 1, pattern input 2, result 3,
    /// then player main inventory 4..30 and hotbar 31..39. Player items are
    /// classified by their concrete Vanilla item families before falling back
    /// to the main-inventory/hotbar shuttle route.
    pub fn loom_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:loom") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const LOOM_MENU_SLOTS: usize = 40;
        let actual_slots = window.container.slots.len();
        if actual_slots != LOOM_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: LOOM_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        if window.container.slots[source_index].is_empty() {
            return Ok(Vec::new());
        }

        match source_index {
            0..=2 => Ok((4..40).collect()),
            3 => Ok((4..40).rev().collect()),
            _ => {
                let source = &window.container.slots[source_index];
                if vanilla_loom_banner_item_ids().contains(&source.item_id) {
                    Ok(vec![0])
                } else if vanilla_loom_dye_item_ids().contains(&source.item_id) {
                    Ok(vec![1])
                } else if vanilla_loom_pattern_item_ids().contains(&source.item_id) {
                    Ok(vec![2])
                } else {
                    match source_index {
                        4..=30 => Ok((31..40).collect()),
                        31..=39 => Ok((4..31).collect()),
                        _ => unreachable!("source index was already bounded to 0..39"),
                    }
                }
            }
        }
    }

    /// Vanilla 1.21.1 MerchantScreenHandler.quickMove route.
    ///
    /// Merchant slots are input 0, input 1, trade output 2, then 36 player
    /// slots. Merchant inputs return to player inventory in forward order;
    /// trade output returns in reverse order (hotbar first). Player QUICK_MOVE
    /// never autofills trade inputs: it only transfers between main inventory
    /// and hotbar. Trade consumption/output remains server-authoritative.
    pub fn merchant_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:merchant") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const MERCHANT_MENU_SLOTS: usize = 39;
        let actual_slots = window.container.slots.len();
        if actual_slots != MERCHANT_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: MERCHANT_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;

        match source_index {
            0 | 1 => Ok((3..39).collect()),
            2 => Ok((3..39).rev().collect()),
            3..=29 => Ok((30..39).collect()),
            30..=38 => Ok((3..30).collect()),
            _ => unreachable!("source index was already bounded to 0..38"),
        }
    }

    /// Vanilla 1.21.1 BrewingStandScreenHandler.quickMove route.
    ///
    /// Slots 0..=2 are one-item potion/bottle slots, slot 3 is the brewing
    /// ingredient slot, slot 4 is the Blaze Powder fuel slot, and slots 5..40
    /// are the player inventory. Vanilla ingredient identity is taken from the
    /// pinned BrewingRecipeRegistry.registerDefaults list. Unknown/modded
    /// ingredients do not receive a guessed route.
    pub fn brewing_stand_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:brewing_stand") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const BREWING_STAND_MENU_SLOTS: usize = 41;
        let actual_slots = window.container.slots.len();
        if actual_slots != BREWING_STAND_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: BREWING_STAND_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        if window.container.slots[source_index].is_empty() {
            return Ok(Vec::new());
        }

        if source_index < 5 {
            return Ok((5..41).rev().collect());
        }

        let source = &window.container.slots[source_index];
        let blaze_powder =
            vanilla_item_id("blaze_powder").expect("Vanilla blaze powder item must be cataloged");
        if source.item_id == blaze_powder {
            // Vanilla's fuel insertion is a short-circuit condition: if it
            // moves any amount, the ingredient slot is not attempted.
            // Fall back only when the FuelSlot cannot accept anything.
            let fuel_slot = &window.container.slots[4];
            let fuel_rule = &window.container.rules[4];
            let fuel_accepts = if fuel_slot.is_empty() {
                fuel_rule.can_insert_stack(source) && fuel_rule.max_count_for(source) > 0
            } else {
                fuel_slot.same_item_and_components(source)
                    && fuel_slot.count < fuel_rule.max_count_for(fuel_slot)
            };
            if fuel_accepts {
                return Ok(vec![4]);
            }

            let ingredient_rule = &window.container.rules[3];
            return if ingredient_rule.can_insert_stack(source) {
                Ok(vec![3])
            } else {
                Ok(Vec::new())
            };
        }
        if vanilla_brewing_ingredient_item_ids().contains(&source.item_id) {
            return Ok(vec![3]);
        }

        let potion_or_bottle = [
            vanilla_item_id("potion").expect("Vanilla potion item must be cataloged"),
            vanilla_item_id("splash_potion").expect("Vanilla splash potion item must be cataloged"),
            vanilla_item_id("lingering_potion")
                .expect("Vanilla lingering potion item must be cataloged"),
            vanilla_item_id("glass_bottle").expect("Vanilla glass bottle item must be cataloged"),
        ];
        if potion_or_bottle.contains(&source.item_id) {
            return Ok(vec![0, 1, 2]);
        }

        match source_index {
            5..=31 => Ok((32..41).collect()),
            32..=40 => Ok((5..32).collect()),
            _ => unreachable!("source index was already bounded to 0..40"),
        }
    }

    /// Vanilla 1.21.1 EnchantmentScreenHandler.quickMove route.
    ///
    /// Slots 0 and 1 move to the player tail in reverse order. A player lapis
    /// stack targets slot 1; any other player stack contributes one item to
    /// slot 0 only while that slot is empty, matching the source handler.
    pub fn enchantment_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:enchantment") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const ENCHANTMENT_MENU_SLOTS: usize = 38;
        let actual_slots = window.container.slots.len();
        if actual_slots != ENCHANTMENT_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: ENCHANTMENT_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;

        match source_index {
            0 | 1 => Ok((2..38).rev().collect()),
            2..=37 => {
                let source = &window.container.slots[source_index];
                if source.is_empty() {
                    return Ok(Vec::new());
                }
                if source.item_id == vanilla_item_id("lapis_lazuli").unwrap() {
                    Ok(vec![1])
                } else if window.container.slots[0].is_empty() {
                    Ok(vec![0])
                } else {
                    Ok(Vec::new())
                }
            }
            _ => unreachable!("source index was already bounded to 0..37"),
        }
    }

    /// Vanilla 1.21.1 CraftingScreenHandler.quickMove route.
    ///
    /// Slots: result 0, crafting input 1..=9, player main 10..=36,
    /// hotbar 37..=45. Input slots move to player inventory in forward order.
    /// Player stacks first target the crafting grid; only when the grid accepts
    /// nothing does Vanilla fall back to the opposite player-inventory section.
    pub fn crafting_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:crafting") {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(
                window.inventory_type,
            ));
        }

        const CRAFTING_MENU_SLOTS: usize = 46;
        let actual_slots = window.container.slots.len();
        if actual_slots != CRAFTING_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: CRAFTING_MENU_SLOTS,
                actual_slots,
            });
        }

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;

        match source_index {
            // The result slot's exact traversal is handled by the specialized
            // crafting QUICK_MOVE planner, but expose vanilla's route so the
            // semantic runtime entry point can validate the source normally.
            0 => Ok((10..46).rev().collect()),
            1..=9 => Ok((10..46).collect()),
            10..=45 => {
                let source = &window.container.slots[source_index];
                let grid_accepts = (1..10).any(|index| {
                    let target = &window.container.slots[index];
                    let rule = &window.container.rules[index];
                    if target.is_empty() {
                        rule.can_insert_stack(source) && rule.max_count_for(source) > 0
                    } else {
                        target.same_item_and_components(source)
                            && rule.max_count_for(target) > target.count
                    }
                });

                if grid_accepts {
                    Ok((1..10).collect())
                } else if source_index < 37 {
                    Ok((37..46).collect())
                } else {
                    Ok((10..37).collect())
                }
            }
            _ => unreachable!("source index was already bounded to 0..45"),
        }
    }

    fn quick_move_targets_for_layout(
        &self,
        source_slot: i16,
        own_slots: usize,
        inventory_type: i32,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        let expected_slots = own_slots + PLAYER_TAIL_SLOTS;
        let actual_slots = window.container.slots.len();
        if actual_slots != expected_slots {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type,
                expected_slots,
                actual_slots,
            });
        }
        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < actual_slots)
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: actual_slots,
            })?;
        if source_index < own_slots {
            Ok((own_slots..actual_slots).rev().collect())
        } else {
            Ok((0..own_slots).collect())
        }
    }

    /// Return the vanilla destination traversal order for a generic 9-slot-row
    /// container (chest-like or 3x3 dispenser/dropper).
    ///
    /// Protocol 767 screen-handler type IDs 0..=5 are generic_9x1 through
    /// generic_9x6; ID 6 is generic_3x3. Other handlers have specialized
    /// slot rules and must use their own adapter rather than this fallback.
    ///
    /// A source in the container area moves toward the 36 player slots in
    /// reverse order (hotbar first); a source in the player tail moves toward
    /// the container area in forward order.
    pub fn generic_container_quick_move_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, InventoryRuntimeError> {
        let window_id = self
            .opened_window
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .windows
            .get(&window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        let Some(inventory_type) = window.inventory_type else {
            return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(None));
        };
        let own_slots = match inventory_type {
            0..=5 => (inventory_type as usize + 1) * 9,
            6 => 9,
            _ => {
                return Err(InventoryRuntimeError::UnsupportedQuickMoveHandler(Some(
                    inventory_type,
                )));
            }
        };
        self.quick_move_targets_for_layout(source_slot, own_slots, inventory_type)
    }

    #[inline]
    pub fn player(&self) -> &ContainerState {
        &self.player
    }

    #[inline]
    pub fn window(&self, window_id: u8) -> Option<&InventoryWindow> {
        self.windows.get(&window_id)
    }

    /// The authoritative 46-slot player screen, including its 2x2 crafting
    /// grid and result slot. This remains available when no container screen
    /// is open; vanilla uses window 0 for inventory clicks in that state.
    #[inline]
    pub fn player_screen_slots(&self) -> &[ItemStack] {
        &self.player.slots
    }

    #[inline]
    pub fn opened_window(&self) -> Option<u8> {
        self.opened_window
    }

    #[inline]
    pub fn cursor(&self) -> &ItemStack {
        &self.cursor
    }

    /// Whether the complete authoritative player inventory has arrived.
    /// Partial Set Slot packets do not establish a complete hand-item snapshot.
    #[inline]
    pub const fn player_inventory_synced(&self) -> bool {
        self.player_inventory_synced
    }

    #[inline]
    pub fn hotbar_slot(&self, slot: u8) -> Option<&ItemStack> {
        if slot > 8 {
            return None;
        }
        self.player.slots.get(PLAYER_HOTBAR_BASE + slot as usize)
    }

    #[inline]
    pub fn offhand(&self) -> Option<&ItemStack> {
        self.player.slots.get(45)
    }
}

fn same_stack_kind(left: &ItemStack, right: &ItemStack) -> bool {
    left.item_id == right.item_id
        && left.max_count == right.max_count
        && left.added_components == right.added_components
        && left.removed_components == right.removed_components
}

fn append_new_drop_entries(
    sync_id: u8,
    after: &ContainerState,
    before: Option<&ContainerState>,
    output: &mut Vec<(u8, ItemStack)>,
) {
    let before_drops = before.map_or(&[][..], |container| container.pending_drops.as_slice());
    for (index, stack) in after.pending_drops.iter().enumerate() {
        let after_occurrences = after.pending_drops[..=index]
            .iter()
            .filter(|candidate| *candidate == stack)
            .count();
        let before_occurrences = before_drops
            .iter()
            .filter(|candidate| *candidate == stack)
            .count();
        if after_occurrences > before_occurrences {
            output.push((sync_id, stack.clone()));
        }
    }
}

/// ScreenHandler state IDs are signed VarInts incremented by Java int
/// arithmetic. Wrapping subtraction preserves ordering across i32 rollover.
fn revision_is_stale(candidate: i32, current: i32) -> bool {
    candidate != current && candidate.wrapping_sub(current) < 0
}

/// Map vanilla PlayerInventory indices to window-0 screen slots.
fn player_inventory_window_zero_slot(index: usize) -> usize {
    match index {
        0..=8 => PLAYER_HOTBAR_BASE + index,
        9..=35 => index,
        36..=39 => 5 + (index - 36),
        40 => 45,
        _ => unreachable!("PlayerInventory index is bounded to 0..=40"),
    }
}

/// Map a vanilla PlayerInventory index to the same slot in a non-player
/// window. Armor and offhand are not present in the standard 36-slot tail.
fn active_window_slot(index: usize, tail_base: Option<usize>) -> Option<usize> {
    let base = tail_base?;
    match index {
        0..=8 => Some(base + PLAYER_MAIN_SLOTS + index),
        9..=35 => Some(base + (index - PLAYER_MAIN_BASE)),
        _ => None,
    }
}

fn read_i32(data: &Value, field: &'static str) -> Result<i32, InventoryRuntimeError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(InventoryRuntimeError::InvalidField(field))
}

fn read_i16(data: &Value, field: &'static str) -> Result<i16, InventoryRuntimeError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| i16::try_from(value).ok())
        .ok_or(InventoryRuntimeError::InvalidField(field))
}

fn read_u8(data: &Value, field: &'static str) -> Result<u8, InventoryRuntimeError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| u8::try_from(value).ok())
        .ok_or(InventoryRuntimeError::InvalidField(field))
}

fn read_usize(data: &Value, field: &'static str) -> Result<usize, InventoryRuntimeError> {
    data.get(field)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(InventoryRuntimeError::InvalidField(field))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::json;

    use super::{InventoryRuntime, InventoryUpdate};
    use crate::{
        player::inventory::{ItemStack, SlotClickAction},
        recipe_runtime::RecipeRuntime,
    };

    fn plain_stack(count: i32, item_id: i32) -> serde_json::Value {
        json!({ "itemCount": count, "itemId": item_id })
    }

    fn open_crafting_window(items: Vec<serde_json::Value>) -> InventoryRuntime {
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
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 19,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    fn single_ingredient_recipe(input_id: i32, output_id: i32, output_count: i32) -> RecipeRuntime {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_single_ingredient",
                    "type": "minecraft:crafting_shapeless",
                    "data": {
                        "group": "",
                        "category": 0,
                        "ingredients": [[plain_stack(1, input_id)]],
                        "result": plain_stack(output_count, output_id)
                    }
                }]
            }))
            .unwrap();
        recipes
    }

    fn stack(count: i32, item_id: i32) -> serde_json::Value {
        json!({
            "itemCount": count,
            "itemId": item_id,
            "components": [{ "type": "damage", "data": 7 }],
            "removeComponents": [{ "type": "unbreakable" }]
        })
    }

    #[test]
    fn full_player_sync_and_slot_updates_decode_item_components() {
        let mut inventory = InventoryRuntime::default();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        items[36] = stack(3, 5);

        assert_eq!(
            inventory
                .apply_packet(
                    "window_items",
                    &json!({
                        "windowId": 0,
                        "stateId": 7,
                        "items": items,
                        "carriedItem": { "itemCount": 0 }
                    }),
                )
                .unwrap(),
            InventoryUpdate::PlayerInventorySynced { slots: 46 }
        );
        let hotbar = &inventory.player().slots[36];
        assert_eq!(hotbar.item_id, 5);
        assert_eq!(hotbar.count, 3);
        assert_eq!(hotbar.added_components["damage"], json!(7));
        assert!(hotbar.removed_components.contains("unbreakable"));
        assert_eq!(inventory.player().revision, 7);

        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 0,
                        "stateId": 8,
                        "slot": 45,
                        "item": stack(1, 9)
                    }),
                )
                .unwrap(),
            InventoryUpdate::SlotChanged {
                window_id: 0,
                slot: 45
            }
        );
        assert_eq!(inventory.offhand().unwrap().item_id, 9);
        assert_eq!(inventory.player().revision, 8);
    }

    #[test]
    fn open_container_tail_is_mirrored_into_player_inventory() {
        let mut inventory = InventoryRuntime::default();
        assert_eq!(
            inventory
                .apply_packet(
                    "open_window",
                    &json!({
                        "windowId": 2,
                        "inventoryType": 5,
                        "windowTitle": { "text": "Container" }
                    }),
                )
                .unwrap(),
            InventoryUpdate::WindowOpened { window_id: 2 }
        );
        assert_eq!(inventory.opened_window(), Some(2));

        let mut items = vec![json!({ "itemCount": 0 }); 63];
        // 63 total slots => the player's 36 slots start at slot 27. Hotbar 0
        // is the 27th entry in that tail, at window slot 54.
        items[54] = stack(4, 12);
        assert_eq!(
            inventory
                .apply_packet(
                    "window_items",
                    &json!({
                        "windowId": 2,
                        "stateId": 11,
                        "items": items,
                        "carriedItem": { "itemCount": 0 }
                    }),
                )
                .unwrap(),
            InventoryUpdate::WindowSynced {
                window_id: 2,
                slots: 63
            }
        );
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 12);
        assert_eq!(inventory.hotbar_slot(0).unwrap().count, 4);
        assert_eq!(
            inventory.player().revision,
            0,
            "syncing a nonzero window must not overwrite the player-screen revision"
        );

        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": 2,
                    "stateId": 12,
                    "slot": 54,
                    "item": stack(2, 13)
                }),
            )
            .unwrap();
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 13);
        assert_eq!(inventory.hotbar_slot(0).unwrap().count, 2);
        assert_eq!(
            inventory.player().revision,
            0,
            "a nonzero-window slot update must not overwrite the player-screen revision"
        );

        assert_eq!(
            inventory
                .apply_packet("close_window", &json!({ "windowId": 2 }))
                .unwrap(),
            InventoryUpdate::WindowClosed { window_id: 2 }
        );
        assert_eq!(inventory.opened_window(), None);
        assert!(inventory.window(2).is_none());
    }

    #[test]
    fn stale_window_updates_are_ignored_after_replacement_or_close() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 2,
                    "inventoryType": 5,
                    "windowTitle": { "text": "First" }
                }),
            )
            .unwrap();
        let mut content = vec![json!({ "itemCount": 0 }); 63];
        content[54] = stack(1, 12);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 2,
                    "stateId": 1,
                    "items": content,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 3,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Second" }
                }),
            )
            .unwrap();
        assert!(inventory.window(2).is_none());
        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 2,
                        "stateId": 2,
                        "slot": 54,
                        "item": stack(1, 99)
                    }),
                )
                .unwrap(),
            InventoryUpdate::Ignored
        );
        assert!(inventory.window(2).is_none());
        assert!(inventory.window(3).is_some());
    }

    #[test]
    fn stale_close_for_replaced_window_preserves_active_cursor() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 2,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Old" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 3,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Current" }
                }),
            )
            .unwrap();

        let items = vec![json!({ "itemCount": 0 }); 63];
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 3,
                    "stateId": 4,
                    "items": items,
                    "carriedItem": stack(2, 15)
                }),
            )
            .unwrap();
        assert_eq!(inventory.opened_window(), Some(3));
        assert_eq!(inventory.cursor().item_id, 15);
        assert_eq!(inventory.cursor().count, 2);

        assert_eq!(
            inventory
                .apply_packet("close_window", &json!({ "windowId": 2 }))
                .unwrap(),
            InventoryUpdate::Ignored
        );
        assert_eq!(inventory.opened_window(), Some(3));
        assert_eq!(inventory.cursor().item_id, 15);
        assert_eq!(inventory.cursor().count, 2);
    }

    #[test]
    fn window_zero_only_allows_hotbar_and_offhand_updates_while_open() {
        let mut inventory = InventoryRuntime::default();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        items[9] = stack(2, 10);
        items[36] = stack(1, 11);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 1,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();

        let mut chest_items = vec![json!({ "itemCount": 0 }); 63];
        chest_items[27] = stack(2, 10);
        chest_items[54] = stack(1, 11);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 2,
                    "items": chest_items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 0,
                        "stateId": 2,
                        "slot": 9,
                        "item": stack(7, 99)
                    }),
                )
                .unwrap(),
            InventoryUpdate::Ignored
        );
        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 0,
                        "stateId": 3,
                        "slot": 36,
                        "item": stack(2, 12)
                    }),
                )
                .unwrap(),
            InventoryUpdate::SlotChanged {
                window_id: 0,
                slot: 36,
            }
        );
        assert_eq!(inventory.player().slots[9].item_id, 10);
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 12);
        // The active container carries a duplicate of player hotbar slot 0
        // at its trailing-tail offset; both copies must stay authoritative.
        assert_eq!(inventory.window(4).unwrap().container.slots[54].item_id, 12);

        let mut player_items = vec![json!({ "itemCount": 0 }); 46];
        player_items[9] = stack(5, 20);
        player_items[36] = stack(4, 21);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 4,
                    "items": player_items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        assert_eq!(inventory.window(4).unwrap().container.slots[27].item_id, 20);
        assert_eq!(inventory.window(4).unwrap().container.slots[54].item_id, 21);
    }

    #[test]
    fn predict_click_does_not_mutate_authoritative_inventory() {
        let mut inventory = InventoryRuntime::default();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        items[36] = stack(1, 5);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 3,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let (predicted, packet) = inventory
            .predict_click(36, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();

        // Original snapshot is untouched until the caller chooses to commit.
        assert_eq!(inventory.hotbar_slot(0).unwrap().count, 1);
        assert!(inventory.cursor().is_empty());
        assert!(predicted.hotbar_slot(0).unwrap().is_empty());
        assert_eq!(predicted.cursor().item_id, 5);
        assert_eq!(packet.cursor.item_id, 5);
        assert!(packet.changed_slots[0].stack.is_empty());
    }

    #[test]
    fn player_inventory_swap_includes_both_changed_slots() {
        let mut inventory = InventoryRuntime::default();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        items[5] = stack(1, 99);
        items[36] = stack(1, 5);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 12,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let packet = inventory
            .click(5, 0, SlotClickAction::Swap, false, &[])
            .unwrap();
        assert_eq!(packet.sync_id, 0);
        assert_eq!(inventory.player().slots[5].item_id, 5);
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 99);
        assert_eq!(
            packet
                .changed_slots
                .iter()
                .map(|entry| (entry.slot, entry.stack.item_id))
                .collect::<Vec<_>>(),
            vec![(5, 5), (36, 99)]
        );
    }

    #[test]
    fn container_swap_updates_player_hotbar_tail_and_click_payload() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 2,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        let mut items = vec![json!({ "itemCount": 0 }); 63];
        items[0] = stack(1, 99);
        items[54] = stack(1, 5);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 2,
                    "stateId": 8,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let packet = inventory
            .click(0, 0, SlotClickAction::Swap, false, &[])
            .unwrap();
        assert_eq!(inventory.window(2).unwrap().container.slots[0].item_id, 5);
        assert_eq!(inventory.window(2).unwrap().container.slots[54].item_id, 99);
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 99);
        assert_eq!(
            packet
                .changed_slots
                .iter()
                .map(|entry| (entry.slot, entry.stack.item_id))
                .collect::<Vec<_>>(),
            vec![(0, 5), (54, 99)]
        );
    }

    #[test]
    fn pickup_from_container_player_tail_updates_canonical_inventory_and_cursor() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 6,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        let mut items = vec![json!({ "itemCount": 0 }); 63];
        items[54] = stack(3, 7);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 6,
                    "stateId": 10,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let packet = inventory
            .click(54, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert!(inventory.window(6).unwrap().container.slots[54].is_empty());
        assert!(inventory.hotbar_slot(0).unwrap().is_empty());
        assert_eq!(inventory.cursor().item_id, 7);
        assert_eq!(packet.cursor.item_id, 7);
        assert_eq!(packet.changed_slots.len(), 1);
        assert_eq!(packet.changed_slots[0].slot, 54);
        assert!(packet.changed_slots[0].stack.is_empty());
    }

    #[test]
    fn player_inventory_sync_id_updates_inventory_indices_without_revision_changes() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 7,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        // PLAYER_INVENTORY (-2) addresses PlayerInventory indices:
        // 0 = hotbar 0, 9 = main inventory 0, 40 = offhand.
        for (slot, count, item_id) in [(0_i16, 2, 6), (9, 3, 7), (40, 1, 8)] {
            assert_eq!(
                inventory
                    .apply_packet(
                        "set_slot",
                        &json!({
                            "windowId": -2,
                            "stateId": 999,
                            "slot": slot,
                            "item": stack(count, item_id)
                        }),
                    )
                    .unwrap(),
                InventoryUpdate::SlotChanged {
                    window_id: -2,
                    slot
                }
            );
        }

        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 6);
        assert_eq!(inventory.hotbar_slot(0).unwrap().count, 2);
        assert_eq!(inventory.player().slots[9].item_id, 7);
        assert_eq!(inventory.player().slots[9].count, 3);
        assert_eq!(inventory.offhand().unwrap().item_id, 8);
        // The -2 path explicitly ignores stateId and cannot move the window-0
        // state counter forward from the last real content/slot update.
        assert_eq!(inventory.player().revision, 7);
    }

    #[test]
    fn player_inventory_sync_id_maps_all_41_vanilla_inventory_slots() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 31,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        for inventory_index in 0..41 {
            let item_id = 1000 + inventory_index as i32;
            let player_screen_slot = super::player_inventory_window_zero_slot(inventory_index);
            assert_eq!(
                inventory
                    .apply_packet(
                        "set_slot",
                        &json!({
                            "windowId": -2,
                            "stateId": 0,
                            "slot": inventory_index,
                            "item": stack(1, item_id)
                        }),
                    )
                    .unwrap(),
                InventoryUpdate::SlotChanged {
                    window_id: -2,
                    slot: inventory_index as i16
                }
            );
            assert_eq!(
                inventory.player().slots[player_screen_slot].item_id,
                item_id,
                "PlayerInventory index {inventory_index} -> player-screen slot {player_screen_slot}"
            );
        }

        // The 41 PlayerInventory entries map to main, hotbar, armor and
        // offhand slots. The five crafting/output slots are not overwritten.
        assert!((0..=4).all(|slot| inventory.player().slots[slot].is_empty()));
        assert_eq!(inventory.player().revision, 31);
    }

    #[test]
    fn crafter_layout_rules_and_quick_move_match_vanilla_1_21_1() {
        for property_first in [false, true] {
            let mut inventory = open_crafter_window(property_first);
            let window = inventory.window(4).unwrap();
            assert_eq!(
                window.inventory_type_key.as_deref(),
                Some("minecraft:crafter_3x3")
            );
            assert_eq!(window.container.slots.len(), 46);
            assert!(
                window.container.rules[0..9]
                    .iter()
                    .all(|rule| rule.can_insert)
            );
            assert!(!window.container.rules[45].can_take);
            assert!(window.container.rules[45].can_quick_move);
            assert!(!window.container.rules[45].can_insert);

            assert_eq!(
                inventory.crafter_quick_move_targets(0).unwrap(),
                (9..45).rev().collect::<Vec<_>>()
            );
            assert_eq!(
                inventory.crafter_quick_move_targets(9).unwrap(),
                (0..9).collect::<Vec<_>>()
            );
            assert_eq!(
                inventory.crafter_quick_move_targets(45).unwrap(),
                (0..9).collect::<Vec<_>>()
            );
            assert!(matches!(
                inventory.crafter_quick_move_targets(46),
                Err(super::InventoryRuntimeError::InvalidSlotIndex {
                    slot: 46,
                    slot_count: 46,
                    ..
                })
            ));

            assert_eq!(
                inventory
                    .apply_packet(
                        "craft_progress_bar",
                        &json!({ "windowId": 4, "property": 3, "value": 1 }),
                    )
                    .unwrap(),
                InventoryUpdate::WindowPropertyChanged {
                    window_id: 4,
                    property: 3,
                    value: 1,
                }
            );
            assert!(!inventory.window(4).unwrap().container.rules[3].can_insert);
            assert!(inventory.window(4).unwrap().container.rules[2].can_insert);
        }
    }

    #[test]
    fn crafter_property_packets_reject_unknown_indices_and_non_boolean_values() {
        let mut inventory = open_crafter_window(false);
        let original_property = inventory.window(4).unwrap().properties.get(&0).copied();
        let original_can_insert = inventory.window(4).unwrap().container.rules[0].can_insert;
        assert!(matches!(
            inventory.apply_packet(
                "craft_progress_bar",
                &json!({ "windowId": 4, "property": 10, "value": 0 }),
            ),
            Err(super::InventoryRuntimeError::InvalidField(
                "crafter property index"
            ))
        ));
        assert!(matches!(
            inventory.apply_packet(
                "craft_progress_bar",
                &json!({ "windowId": 4, "property": 0, "value": 2 }),
            ),
            Err(super::InventoryRuntimeError::InvalidField(
                "crafter property value"
            ))
        ));
        assert_eq!(
            inventory.window(4).unwrap().properties.get(&0).copied(),
            original_property
        );
        assert_eq!(
            inventory.window(4).unwrap().container.rules[0].can_insert,
            original_can_insert
        );
    }

    #[test]
    fn crafter_player_quick_move_requires_synchronized_enabled_states() {
        let inventory = open_generic_window(7, 10);
        assert!(matches!(
            inventory.crafter_quick_move_targets(9),
            Err(super::InventoryRuntimeError::CrafterKnowledgeUnavailable)
        ));
        assert_eq!(
            inventory.crafter_quick_move_targets(0).unwrap(),
            (9..45).rev().collect::<Vec<_>>()
        );
        assert!(matches!(
            inventory.crafter_quick_move_targets(45),
            Err(super::InventoryRuntimeError::CrafterKnowledgeUnavailable)
        ));
    }

    #[test]
    fn player_inventory_is_unsynced_until_complete_window_zero_content() {
        let mut inventory = InventoryRuntime::default();
        assert!(!inventory.player_inventory_synced());

        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -2,
                    "stateId": 0,
                    "slot": 0,
                    "item": { "itemCount": 1, "itemId": 1 }
                }),
            )
            .unwrap();
        assert!(!inventory.player_inventory_synced());

        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        assert!(inventory.player_inventory_synced());
    }

    #[test]
    fn player_inventory_sync_id_mirrors_all_36_main_and_hotbar_slots_into_open_window() {
        let mut inventory = InventoryRuntime::default();
        // Establish an independent window-0 revision before opening the chest.
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 14,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 5,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 5,
                    "stateId": 22,
                    "items": vec![json!({ "itemCount": 0 }); 63],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let total_slots = inventory.window(5).unwrap().container.slots.len();
        let tail_base = total_slots - super::PLAYER_TAIL_SLOTS;
        for inventory_index in 0..36 {
            let item_id = 2000 + inventory_index as i32;
            let player_screen_slot = super::player_inventory_window_zero_slot(inventory_index);
            let tail_offset = if inventory_index < 9 {
                super::PLAYER_MAIN_SLOTS + inventory_index
            } else {
                inventory_index - 9
            };
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": -2,
                        "stateId": 0,
                        "slot": inventory_index,
                        "item": stack(1, item_id)
                    }),
                )
                .unwrap();

            assert_eq!(
                inventory.player().slots[player_screen_slot].item_id,
                item_id,
                "canonical player slot for inventory index {inventory_index}"
            );
            assert_eq!(
                inventory.window(5).unwrap().container.slots[tail_base + tail_offset].item_id,
                item_id,
                "active window tail for inventory index {inventory_index}"
            );
        }

        assert_eq!(inventory.window(5).unwrap().container.revision, 22);
        assert_eq!(inventory.player().revision, 14);
    }

    #[test]
    fn player_inventory_sync_id_mirrors_main_and_hotbar_into_open_container_tail() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 14,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 7,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 21,
                    "items": vec![json!({ "itemCount": 0 }); 63],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        let player_revision_before_special_updates = inventory.player().revision;
        assert_eq!(
            player_revision_before_special_updates, 14,
            "window 7 stateId must not overwrite the independent window-0 revision"
        );

        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -2,
                    "stateId": 0,
                    "slot": 0,
                    "item": stack(2, 11)
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -2,
                    "stateId": 0,
                    "slot": 9,
                    "item": stack(3, 12)
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -2,
                    "stateId": 0,
                    "slot": 40,
                    "item": stack(1, 13)
                }),
            )
            .unwrap();

        let chest = &inventory.window(7).unwrap().container;
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 11);
        assert_eq!(inventory.hotbar_slot(0).unwrap().count, 2);
        assert_eq!(chest.slots[54].item_id, 11);
        assert_eq!(chest.slots[54].count, 2);
        assert_eq!(inventory.player().slots[9].item_id, 12);
        assert_eq!(chest.slots[27].item_id, 12);
        // Offhand is present in window 0 but absent from the active 36-slot tail.
        assert_eq!(inventory.offhand().unwrap().item_id, 13);
        assert_eq!(chest.revision, 21);
        assert_eq!(
            inventory.player().revision,
            player_revision_before_special_updates
        );
    }

    #[test]
    fn player_inventory_sync_id_rejects_slot_indices_outside_player_inventory() {
        let mut inventory = InventoryRuntime::default();
        for slot in [-1_i16, 41_i16] {
            assert!(matches!(
                inventory.apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": -2,
                        "stateId": 0,
                        "slot": slot,
                        "item": stack(1, 5)
                    }),
                ),
                Err(super::InventoryRuntimeError::InvalidPlayerInventorySlot(actual))
                    if actual == slot
            ));
        }
    }

    fn open_crafter_window(property_first: bool) -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 7,
                    "windowTitle": { "text": "Crafter" }
                }),
            )
            .unwrap();
        if property_first {
            for property in 0..10 {
                inventory
                    .apply_packet(
                        "craft_progress_bar",
                        &json!({ "windowId": 4, "property": property, "value": 0 }),
                    )
                    .unwrap();
            }
        }
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 3,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        if !property_first {
            for property in 0..10 {
                inventory
                    .apply_packet(
                        "craft_progress_bar",
                        &json!({ "windowId": 4, "property": property, "value": 0 }),
                    )
                    .unwrap();
            }
        }
        inventory
    }

    fn open_generic_window(inventory_type: i32, own_slots: usize) -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": inventory_type,
                    "windowTitle": { "text": "Generic container" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 3,
                    "items": vec![json!({ "itemCount": 0 }); own_slots + 36],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    #[test]
    fn vanilla_menu_registry_resolves_all_1_21_1_screen_handler_ids() {
        let expected = [
            (0, "minecraft:generic_9x1"),
            (1, "minecraft:generic_9x2"),
            (2, "minecraft:generic_9x3"),
            (3, "minecraft:generic_9x4"),
            (4, "minecraft:generic_9x5"),
            (5, "minecraft:generic_9x6"),
            (6, "minecraft:generic_3x3"),
            (7, "minecraft:crafter_3x3"),
            (8, "minecraft:anvil"),
            (9, "minecraft:beacon"),
            (10, "minecraft:blast_furnace"),
            (11, "minecraft:brewing_stand"),
            (12, "minecraft:crafting"),
            (13, "minecraft:enchantment"),
            (14, "minecraft:furnace"),
            (15, "minecraft:grindstone"),
            (16, "minecraft:hopper"),
            (17, "minecraft:lectern"),
            (18, "minecraft:loom"),
            (19, "minecraft:merchant"),
            (20, "minecraft:shulker_box"),
            (21, "minecraft:smithing"),
            (22, "minecraft:smoker"),
            (23, "minecraft:cartography_table"),
            (24, "minecraft:stonecutter"),
        ];

        for (id, key) in expected {
            assert_eq!(
                super::vanilla_1_21_1_menu_key(id),
                Some(key),
                "menu id {id}"
            );
        }
        assert_eq!(super::vanilla_1_21_1_menu_key(-1), None);
        assert_eq!(super::vanilla_1_21_1_menu_key(25), None);
        assert_eq!(super::vanilla_1_21_1_menu_key(77), None);
    }

    #[test]
    fn stonecutter_menu_configures_authoritative_output_slot() {
        let inventory = open_generic_window(24, 2);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:stonecutter")
        );
        assert_eq!(window.container.slots.len(), 38);
        assert!(window.container.rules[0].can_insert);
        assert!(!window.container.rules[1].can_take);
        assert!(!window.container.rules[1].can_insert);
    }

    #[test]
    fn stonecutter_quick_move_uses_recipe_input_and_vanilla_slot_ranges() {
        let mut inventory = open_generic_window(24, 2);
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(1, 1, 64);
            window.container.slots[1] = ItemStack::new(2, 1, 64);
            window.container.slots[2] = ItemStack::new(3, 1, 64);
            window.container.slots[29] = ItemStack::new(4, 1, 64);
        }

        assert_eq!(
            inventory.stonecutter_quick_move_targets(0, false).unwrap(),
            (2..38).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.stonecutter_quick_move_targets(1, false).unwrap(),
            (2..38).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.stonecutter_quick_move_targets(2, true).unwrap(),
            vec![0]
        );
        assert_eq!(
            inventory.stonecutter_quick_move_targets(2, false).unwrap(),
            (29..38).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.stonecutter_quick_move_targets(29, false).unwrap(),
            (2..29).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.stonecutter_quick_move_targets(29, true).unwrap(),
            vec![0]
        );
    }

    #[test]
    fn stonecutter_quick_move_rejects_invalid_layout_and_source() {
        let mut malformed = open_generic_window(24, 2);
        malformed.windows.get_mut(&4).unwrap().container.slots.pop();
        assert!(matches!(
            malformed.stonecutter_quick_move_targets(0, false),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                expected_slots: 38,
                actual_slots: 37,
                ..
            })
        ));

        let inventory = open_generic_window(24, 2);
        assert!(matches!(
            inventory.stonecutter_quick_move_targets(38, false),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 38,
                slot_count: 38,
                ..
            })
        ));
    }

    #[test]
    fn generic_9x3_quick_move_routes_container_to_player_tail_in_reverse_order() {
        let inventory = open_generic_window(2, 27);
        assert_eq!(
            inventory.generic_container_quick_move_targets(0).unwrap(),
            (27..63).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.generic_container_quick_move_targets(26).unwrap(),
            (27..63).rev().collect::<Vec<_>>()
        );
    }

    #[test]
    fn generic_9x3_quick_move_routes_player_tail_to_container_in_forward_order() {
        let inventory = open_generic_window(2, 27);
        assert_eq!(
            inventory.generic_container_quick_move_targets(27).unwrap(),
            (0..27).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.generic_container_quick_move_targets(62).unwrap(),
            (0..27).collect::<Vec<_>>()
        );
    }

    #[test]
    fn generic_3x3_quick_move_uses_nine_container_slots() {
        let inventory = open_generic_window(6, 9);
        assert_eq!(
            inventory.generic_container_quick_move_targets(0).unwrap(),
            (9..45).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.generic_container_quick_move_targets(9).unwrap(),
            (0..9).collect::<Vec<_>>()
        );
    }

    #[test]
    fn hopper_quick_move_uses_pinned_vanilla_menu_id_and_slot_order() {
        // In pinned 1.21.1 ScreenHandlerType registration order, Hopper is 16.
        let inventory = open_generic_window(16, 5);
        assert_eq!(
            inventory.window(4).unwrap().inventory_type_key.as_deref(),
            Some("minecraft:hopper")
        );
        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (5..41).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(4).unwrap(),
            (5..41).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(5).unwrap(),
            (0..5).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(40).unwrap(),
            (0..5).collect::<Vec<_>>()
        );
    }

    #[test]
    fn hopper_adapter_rejects_wrong_slot_count() {
        let inventory = open_generic_window(16, 4);
        assert!(matches!(
            inventory.quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 16,
                expected_slots: 41,
                actual_slots: 40
            })
        ));
    }

    #[test]
    fn crafting_handler_routes_player_and_input_slots_using_vanilla_order() {
        let mut inventory = open_generic_window(12, 10);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:crafting")
        );
        assert_eq!(window.container.slots.len(), 46);
        assert!(!window.container.rules[0].can_take);
        assert!(!window.container.rules[0].can_insert);

        assert_eq!(
            inventory.quick_move_targets(1).unwrap(),
            (10..46).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(10).unwrap(),
            (1..10).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(37).unwrap(),
            (1..10).collect::<Vec<_>>()
        );

        let stone_id = super::vanilla_item_id("stone").unwrap();
        let dirt_id = super::vanilla_item_id("dirt").unwrap();
        let mut slots = vec![json!({ "itemCount": 0 }); 46];
        for slot in slots.iter_mut().take(10).skip(1) {
            *slot = stack(64, stone_id);
        }
        slots[10] = stack(1, stone_id);
        slots[37] = stack(1, dirt_id);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 4,
                    "items": slots,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        // Vanilla tries the crafting grid first. Only if it accepts nothing
        // does it fall back from main inventory to hotbar or vice versa.
        assert_eq!(
            inventory.quick_move_targets(10).unwrap(),
            (37..46).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(37).unwrap(),
            (10..37).collect::<Vec<_>>()
        );
    }

    #[test]
    fn crafting_input_quick_move_is_predicted_and_result_route_is_vanilla_ordered() {
        let mut inventory = open_generic_window(12, 10);
        let oak_log_id = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks_id = super::vanilla_item_id("oak_planks").unwrap();
        let mut slots = vec![json!({ "itemCount": 0 }); 46];
        slots[37] = stack(3, oak_log_id);
        slots[0] = stack(4, oak_planks_id);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 5,
                    "items": slots,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let targets = inventory.quick_move_targets(37).unwrap();
        assert_eq!(targets, (1..10).collect::<Vec<_>>());
        let predicted = inventory
            .click(37, 0, SlotClickAction::QuickMove, false, &targets)
            .unwrap();
        assert!(predicted.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == oak_log_id && entry.stack.count == 3
        }));
        assert!(
            predicted
                .changed_slots
                .iter()
                .any(|entry| { entry.slot == 37 && entry.stack.is_empty() })
        );

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (10..46).rev().collect::<Vec<_>>()
        );
        assert!(matches!(
            inventory.click(0, 0, SlotClickAction::Pickup, false, &[]),
            Err(super::InventoryRuntimeError::CraftingResultPredictionUnavailable)
        ));
        assert_eq!(inventory.window(4).unwrap().container.slots[0].count, 4);
    }

    #[test]
    fn crafting_result_pickup_updates_grid_cursor_and_packet_slots_atomically() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[5] = plain_stack(2, oak_log);
        let inventory = open_crafting_window(items);

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(2),
                },
            )
            .unwrap();

        assert_eq!(packet.sync_id, 7);
        assert_eq!(packet.revision, 19);
        assert_eq!(packet.changed_slots.len(), 1);
        assert_eq!(packet.changed_slots[0].slot, 5);
        assert_eq!(packet.changed_slots[0].stack.count, 1);
        assert_eq!(packet.cursor.item_id, oak_planks);
        assert_eq!(packet.cursor.count, 4);
        assert_eq!(predicted.window(7).unwrap().container.slots[5].count, 1);
        assert_eq!(predicted.window(7).unwrap().container.slots[0].count, 4);
        assert_eq!(predicted.cursor().count, 4);
        assert!(inventory.cursor().is_empty());
    }

    #[test]
    fn crafting_result_right_pickup_takes_half_but_consumes_one_recipe() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(3, oak_log);
        let inventory = open_crafting_window(items);

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                1,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        assert_eq!(packet.cursor.item_id, oak_planks);
        assert_eq!(packet.cursor.count, 2);
        assert_eq!(predicted.window(7).unwrap().container.slots[1].count, 2);
        assert_eq!(predicted.window(7).unwrap().container.slots[0].count, 4);
    }

    #[test]
    fn crafting_result_pickup_is_a_noop_when_cursor_cannot_fit_the_full_output() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(2, oak_log);
        let mut inventory = open_crafting_window(items);
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 20,
                    "slot": -1,
                    "item": plain_stack(62, oak_planks)
                }),
            )
            .unwrap();

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                1,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        assert!(packet.changed_slots.is_empty());
        assert_eq!(packet.cursor.count, 62);
        assert_eq!(predicted.window(7).unwrap().container.slots[1].count, 2);
        assert_eq!(predicted.cursor().count, 62);
    }

    #[test]
    fn crafting_result_pickup_clears_result_when_last_ingredient_is_consumed() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(1, oak_log);
        let inventory = open_crafting_window(items);

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        assert!(predicted.window(7).unwrap().container.slots[0].is_empty());
        assert!(predicted.window(7).unwrap().container.slots[1].is_empty());
        assert_eq!(
            packet
                .changed_slots
                .iter()
                .map(|slot| slot.slot)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(packet.cursor.count, 4);
    }

    #[test]
    fn crafting_result_pickup_preserves_remainder_and_merges_visible_player_tail() {
        let honey_bottle = super::vanilla_item_id("honey_bottle").unwrap();
        let glass_bottle = super::vanilla_item_id("glass_bottle").unwrap();
        let output_id = super::vanilla_item_id("sugar").unwrap();
        let recipes = single_ingredient_recipe(honey_bottle, output_id, 1);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(1, output_id);
        items[1] = plain_stack(2, honey_bottle);
        // Crafting slot 10 is player-inventory index 9 (first main slot).
        items[10] = plain_stack(63, glass_bottle);
        let inventory = open_crafting_window(items);

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        assert_eq!(predicted.window(7).unwrap().container.slots[1].count, 1);
        assert_eq!(predicted.window(7).unwrap().container.slots[10].count, 64);
        assert_eq!(predicted.player().slots[9].count, 64);
        assert!(
            packet
                .changed_slots
                .iter()
                .any(|slot| slot.slot == 10 && slot.stack.count == 64)
        );
        assert_eq!(
            predicted.window(7).unwrap().container.slots[0].item_id,
            output_id
        );
        assert_eq!(predicted.cursor().item_id, output_id);
        assert_eq!(glass_bottle, predicted.player().slots[9].item_id);
    }

    #[test]
    fn crafting_result_quick_move_predicts_the_complete_repeated_vanilla_loop() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(3, oak_log);
        let inventory = open_crafting_window(items);
        let targets = inventory.quick_move_targets(0).unwrap();

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::QuickMove,
                false,
                &targets,
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        assert_eq!(packet.sync_id, 7);
        assert_eq!(packet.revision, 19);
        assert_eq!(packet.slot, 0);
        assert_eq!(packet.action, SlotClickAction::QuickMove);
        assert!(packet.cursor.is_empty());
        assert!(
            packet
                .changed_slots
                .iter()
                .any(|entry| { entry.slot == 1 && entry.stack.is_empty() })
        );
        assert!(packet.changed_slots.iter().any(|entry| {
            entry.slot == 45 && entry.stack.item_id == oak_planks && entry.stack.count == 12
        }));

        let window = predicted.window(7).unwrap();
        assert!(window.container.slots[0].is_empty());
        assert!(window.container.slots[1].is_empty());
        assert_eq!(window.container.slots[45].item_id, oak_planks);
        assert_eq!(window.container.slots[45].count, 12);
        assert_eq!(predicted.player().slots[44].count, 12);
        assert!(window.container.pending_drops.is_empty());
    }

    #[test]
    fn crafting_result_quick_move_tracks_partial_output_as_world_drop() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let stone = super::vanilla_item_id("stone").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        for slot in items.iter_mut().skip(10) {
            *slot = plain_stack(64, stone);
        }
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(2, oak_log);
        items[45] = plain_stack(62, oak_planks);
        let inventory = open_crafting_window(items);
        let targets = inventory.quick_move_targets(0).unwrap();

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::QuickMove,
                false,
                &targets,
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        let window = predicted.window(7).unwrap();
        assert_eq!(window.container.slots[45].count, 64);
        assert_eq!(window.container.slots[1].count, 1);
        assert_eq!(window.container.slots[0].count, 4);
        assert_eq!(window.container.pending_drops.len(), 1);
        assert_eq!(window.container.pending_drops[0].item_id, oak_planks);
        assert_eq!(window.container.pending_drops[0].count, 2);
        assert_eq!(
            packet
                .changed_slots
                .iter()
                .find(|entry| entry.slot == 45)
                .unwrap()
                .stack
                .count,
            64
        );
    }

    #[test]
    fn crafting_result_quick_move_does_not_consume_inputs_when_player_inventory_is_full() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let stone = super::vanilla_item_id("stone").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        for slot in items.iter_mut().skip(10) {
            *slot = plain_stack(64, stone);
        }
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(2, oak_log);
        let inventory = open_crafting_window(items);
        let targets = inventory.quick_move_targets(0).unwrap();

        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::QuickMove,
                false,
                &targets,
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();

        let window = predicted.window(7).unwrap();
        assert_eq!(window.container.slots[0].count, 4);
        assert_eq!(window.container.slots[1].count, 2);
        assert!(window.container.pending_drops.is_empty());
        assert!(packet.changed_slots.is_empty());
    }

    #[test]
    fn crafting_result_pickup_requires_server_confirmed_hotbar_and_supported_mode() {
        let oak_log = super::vanilla_item_id("oak_log").unwrap();
        let oak_planks = super::vanilla_item_id("oak_planks").unwrap();
        let recipes = single_ingredient_recipe(oak_log, oak_planks, 4);
        let mut items = vec![plain_stack(0, 0); 46];
        items[0] = plain_stack(4, oak_planks);
        items[1] = plain_stack(1, oak_log);
        let inventory = open_crafting_window(items);

        assert!(matches!(
            inventory.predict_click_with_crafting(
                0,
                0,
                SlotClickAction::Pickup,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: None,
                },
            ),
            Err(super::InventoryRuntimeError::MissingSelectedHotbarSlot)
        ));
        let (predicted, packet) = inventory
            .predict_click_with_crafting(
                0,
                0,
                SlotClickAction::QuickMove,
                false,
                &[],
                super::CraftingPredictionContext {
                    recipes: &recipes,
                    selected_hotbar_slot: Some(0),
                },
            )
            .unwrap();
        assert_eq!(packet.action, SlotClickAction::QuickMove);
        assert!(packet.cursor.is_empty());
        assert!(predicted.window(7).unwrap().container.slots[0].is_empty());
        assert!(predicted.window(7).unwrap().container.slots[1].is_empty());
        assert_eq!(
            predicted.window(7).unwrap().container.slots[45].item_id,
            oak_planks
        );
        assert_eq!(predicted.window(7).unwrap().container.slots[45].count, 4);
        // Prediction is isolated: no caller-owned authoritative snapshot changed.
        assert_eq!(inventory.window(7).unwrap().container.slots[1].count, 1);
        assert!(inventory.cursor().is_empty());
    }

    #[test]
    fn crafting_pickup_all_excludes_the_result_slot() {
        let mut inventory = open_generic_window(12, 10);
        let planks_id = super::vanilla_item_id("oak_planks").unwrap();
        let mut slots = vec![json!({ "itemCount": 0 }); 46];
        slots[0] = stack(4, planks_id);
        slots[11] = stack(4, planks_id);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 6,
                    "items": slots,
                    "carriedItem": stack(60, planks_id)
                }),
            )
            .unwrap();

        let packet = inventory
            .click(10, 0, SlotClickAction::PickupAll, false, &[])
            .unwrap();
        assert_eq!(packet.cursor.item_id, planks_id);
        assert_eq!(packet.cursor.count, 64);
        let window = inventory.window(4).unwrap();
        assert_eq!(window.container.slots[0].count, 4);
        assert!(window.container.slots[11].is_empty());
    }

    #[test]
    fn crafting_adapter_rejects_wrong_layout_and_out_of_range_sources() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 12,
                    "windowTitle": { "text": "Crafting" }
                }),
            )
            .unwrap();
        let result = inventory.apply_packet(
            "window_items",
            &json!({
                "windowId": 4,
                "stateId": 3,
                "items": vec![json!({ "itemCount": 0 }); 45],
                "carriedItem": { "itemCount": 0 }
            }),
        );
        assert!(matches!(
            result,
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 12,
                expected_slots: 46,
                actual_slots: 45
            })
        ));

        let inventory = open_generic_window(12, 10);
        assert!(matches!(
            inventory.quick_move_targets(46),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 46,
                slot_count: 46,
                ..
            })
        ));
    }

    #[test]
    fn shulker_box_quick_move_uses_63_slot_vanilla_layout_and_direction() {
        // Shulker Box is raw menu ID 20 in the pinned 1.21.1 registration order.
        let inventory = open_generic_window(20, 27);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:shulker_box")
        );
        assert_eq!(window.container.slots.len(), 63);

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (27..63).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(26).unwrap(),
            (27..63).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(27).unwrap(),
            (0..27).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(62).unwrap(),
            (0..27).collect::<Vec<_>>()
        );
        assert!(matches!(
            inventory.quick_move_targets(63),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 63,
                slot_count: 63,
                ..
            })
        ));
    }

    #[test]
    fn shulker_box_storage_rejects_all_17_vanilla_shulker_items_only() {
        let inventory = open_generic_window(20, 27);
        let window = inventory.window(4).unwrap();
        let blocked_ids = super::vanilla_shulker_box_item_ids();
        assert_eq!(blocked_ids.len(), 17);

        let stone = ItemStack::new(super::vanilla_item_id("stone").unwrap(), 1, 64);
        for rule in &window.container.rules[..27] {
            assert!(rule.blocked_item_ids.is_some());
            assert!(rule.can_insert_stack(&stone));
            for item_id in blocked_ids {
                let nested = ItemStack::new(*item_id, 1, 64);
                assert!(
                    !rule.can_insert_stack(&nested),
                    "Shulker storage accepted nested item ID {item_id}"
                );
            }
        }

        let nested = ItemStack::new(super::vanilla_item_id("shulker_box").unwrap(), 1, 1);
        for rule in &window.container.rules[27..] {
            assert!(rule.blocked_item_ids.is_none());
            assert!(rule.can_insert_stack(&nested));
        }
    }

    #[test]
    fn shulker_quick_move_refuses_nested_boxes_but_accepts_ordinary_items() {
        let mut inventory = open_generic_window(20, 27);
        let nested_id = super::vanilla_item_id("red_shulker_box").unwrap();
        let stone_id = super::vanilla_item_id("stone").unwrap();
        let mut slots = vec![json!({ "itemCount": 0 }); 63];
        slots[54] = stack(1, nested_id);
        slots[55] = stack(4, stone_id);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 4,
                    "items": slots,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let nested_targets = inventory.quick_move_targets(54).unwrap();
        let nested_move = inventory
            .click(54, 0, SlotClickAction::QuickMove, false, &nested_targets)
            .unwrap();
        assert!(nested_move.changed_slots.is_empty());
        let window = inventory.window(4).unwrap();
        assert_eq!(window.container.slots[54].item_id, nested_id);
        assert_eq!(window.container.slots[54].count, 1);
        assert!(window.container.slots[..27].iter().all(ItemStack::is_empty));

        let stone_targets = inventory.quick_move_targets(55).unwrap();
        let stone_move = inventory
            .click(55, 0, SlotClickAction::QuickMove, false, &stone_targets)
            .unwrap();
        assert!(
            stone_move
                .changed_slots
                .iter()
                .any(|entry| { entry.slot == 55 && entry.stack.is_empty() })
        );
        assert!(stone_move.changed_slots.iter().any(|entry| {
            entry.slot == 0 && entry.stack.item_id == stone_id && entry.stack.count == 4
        }));
        let window = inventory.window(4).unwrap();
        assert_eq!(window.container.slots[0].item_id, stone_id);
        assert_eq!(window.container.slots[0].count, 4);
        assert!(window.container.slots[55].is_empty());
    }

    #[test]
    fn shulker_box_adapter_rejects_wrong_layout() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 20,
                    "windowTitle": { "text": "Shulker Box" }
                }),
            )
            .unwrap();
        let result = inventory.apply_packet(
            "window_items",
            &json!({
                "windowId": 4,
                "stateId": 3,
                "items": vec![json!({ "itemCount": 0 }); 62],
                "carriedItem": { "itemCount": 0 }
            }),
        );
        assert!(matches!(
            result,
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 20,
                expected_slots: 63,
                actual_slots: 62
            })
        ));
    }

    #[test]
    fn quick_move_rejects_unknown_menu_id_instead_of_guessing() {
        let inventory = open_generic_window(77, 5);
        assert!(matches!(
            inventory.quick_move_targets(0),
            Err(super::InventoryRuntimeError::UnsupportedQuickMoveHandler(
                Some(77)
            ))
        ));
    }

    #[test]
    fn enchantment_menu_applies_lapis_and_single_item_slot_rules() {
        let inventory = open_generic_window(13, 2);
        let window = inventory.window(4).unwrap();
        let lapis_id = super::vanilla_item_id("lapis_lazuli").unwrap();

        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:enchantment")
        );
        assert_eq!(window.container.slots.len(), 38);
        assert_eq!(window.container.rules[0].max_count, 1);
        assert!(
            window.container.rules[1].can_insert_stack(&super::ItemStack::new(lapis_id, 1, 64))
        );
        assert!(!window.container.rules[1].can_insert_stack(&super::ItemStack::new(1, 1, 64)));
    }

    #[test]
    fn enchantment_quick_move_routes_match_vanilla_source_logic() {
        let mut inventory = open_generic_window(13, 2);
        let lapis_id = super::vanilla_item_id("lapis_lazuli").unwrap();
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[2] = super::ItemStack::new(lapis_id, 12, 64);
            window.container.slots[3] = super::ItemStack::new(1, 16, 64);
        }

        assert_eq!(
            inventory.enchantment_quick_move_targets(0).unwrap(),
            (2..38).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.enchantment_quick_move_targets(1).unwrap(),
            (2..38).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.enchantment_quick_move_targets(2).unwrap(),
            vec![1]
        );
        assert_eq!(
            inventory.enchantment_quick_move_targets(3).unwrap(),
            vec![0]
        );

        inventory.windows.get_mut(&4).unwrap().container.slots[0] =
            super::ItemStack::new(838, 1, 1);
        assert!(
            inventory
                .enchantment_quick_move_targets(3)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn enchantment_quick_move_rejects_invalid_layout_and_source() {
        let mut wrong_layout = open_generic_window(13, 2);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(37);
        assert!(matches!(
            wrong_layout.enchantment_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 13,
                expected_slots: 38,
                actual_slots: 37
            })
        ));

        let inventory = open_generic_window(13, 2);
        assert!(matches!(
            inventory.enchantment_quick_move_targets(38),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 38,
                slot_count: 38,
                ..
            })
        ));
    }

    #[test]
    fn anvil_menu_applies_forging_slots_and_defers_output_prediction() {
        let inventory = open_generic_window(8, 3);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:anvil")
        );
        assert_eq!(window.container.slots.len(), 39);
        assert!(window.container.rules[0].can_insert);
        assert!(window.container.rules[1].can_insert);
        assert!(!window.container.rules[2].can_take);
        assert!(!window.container.rules[2].can_insert);
    }

    #[test]
    fn anvil_quick_move_routes_match_forging_handler_source_logic() {
        let mut inventory = open_generic_window(8, 3);
        let stone_id = super::vanilla_item_id("stone").unwrap();
        let dirt_id = super::vanilla_item_id("dirt").unwrap();
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(dirt_id, 4, 64);
            window.container.slots[3] = ItemStack::new(stone_id, 7, 64);
        }

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(1).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(2).unwrap(),
            (3..39).rev().collect::<Vec<_>>()
        );
        assert_eq!(inventory.quick_move_targets(3).unwrap(), vec![0, 1]);
        assert_eq!(inventory.quick_move_targets(38).unwrap(), vec![0, 1]);

        // ForgingScreenHandler tries both inputs in forward order. Since input
        // 0 contains a different item, the Stone stack is inserted into input 1.
        let targets = inventory.quick_move_targets(3).unwrap();
        let packet = inventory
            .click(3, 0, SlotClickAction::QuickMove, false, &targets)
            .unwrap();
        assert!(packet.changed_slots.iter().any(|entry| {
            entry.slot == 1 && entry.stack.item_id == stone_id && entry.stack.count == 7
        }));
        assert!(
            packet
                .changed_slots
                .iter()
                .any(|entry| entry.slot == 3 && entry.stack.is_empty())
        );

        // The result stack is intentionally not consumed locally: its validity,
        // XP cost and input consumption are all computed by the server.
        let output = inventory.windows.get_mut(&4).unwrap();
        output.container.slots[2] = ItemStack::new(stone_id, 1, 64);
        let output_targets = inventory.quick_move_targets(2).unwrap();
        let output_packet = inventory
            .click(2, 0, SlotClickAction::QuickMove, false, &output_targets)
            .unwrap();
        assert!(output_packet.changed_slots.is_empty());
        assert_eq!(inventory.window(4).unwrap().container.slots[2].count, 1);
    }

    #[test]
    fn anvil_routes_reject_wrong_layout_and_out_of_range_source() {
        let mut wrong_layout = open_generic_window(8, 3);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(38);
        assert!(matches!(
            wrong_layout.anvil_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 8,
                expected_slots: 39,
                actual_slots: 38
            })
        ));

        let inventory = open_generic_window(8, 3);
        assert!(matches!(
            inventory.anvil_quick_move_targets(39),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 39,
                slot_count: 39,
                ..
            })
        ));
        assert!(matches!(
            inventory.anvil_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: -1,
                slot_count: 39,
                ..
            })
        ));
    }

    #[test]
    fn cartography_menu_applies_vanilla_layout_and_item_class_rules() {
        let inventory = open_generic_window(23, 3);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:cartography_table")
        );
        assert_eq!(window.container.slots.len(), 39);

        let filled_map = ItemStack::new(super::vanilla_item_id("filled_map").unwrap(), 1, 1);
        let paper = ItemStack::new(super::vanilla_item_id("paper").unwrap(), 1, 64);
        let map = ItemStack::new(super::vanilla_item_id("map").unwrap(), 1, 64);
        let glass_pane = ItemStack::new(super::vanilla_item_id("glass_pane").unwrap(), 1, 64);
        let stone = ItemStack::new(super::vanilla_item_id("stone").unwrap(), 1, 64);

        assert!(window.container.rules[0].can_insert_stack(&filled_map));
        assert!(!window.container.rules[0].can_insert_stack(&paper));
        assert!(window.container.rules[1].can_insert_stack(&paper));
        assert!(window.container.rules[1].can_insert_stack(&map));
        assert!(window.container.rules[1].can_insert_stack(&glass_pane));
        assert!(!window.container.rules[1].can_insert_stack(&stone));
        assert!(!window.container.rules[2].can_take);
        assert!(!window.container.rules[2].can_insert);
    }

    #[test]
    fn cartography_quick_move_routes_special_items_and_preserves_vanilla_ranges() {
        let mut inventory = open_generic_window(23, 3);
        let filled_map_id = super::vanilla_item_id("filled_map").unwrap();
        let paper_id = super::vanilla_item_id("paper").unwrap();
        let map_id = super::vanilla_item_id("map").unwrap();
        let pane_id = super::vanilla_item_id("glass_pane").unwrap();
        let stone_id = super::vanilla_item_id("stone").unwrap();
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(filled_map_id, 1, 1);
            window.container.slots[1] = ItemStack::new(paper_id, 4, 64);
            window.container.slots[2] = ItemStack::new(filled_map_id, 1, 1);
            window.container.slots[3] = ItemStack::new(filled_map_id, 1, 1);
            window.container.slots[4] = ItemStack::new(paper_id, 4, 64);
            window.container.slots[5] = ItemStack::new(map_id, 4, 64);
            window.container.slots[6] = ItemStack::new(pane_id, 4, 64);
            window.container.slots[7] = ItemStack::new(stone_id, 4, 64);
            window.container.slots[30] = ItemStack::new(stone_id, 4, 64);
        }

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(1).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(2).unwrap(),
            (3..39).rev().collect::<Vec<_>>()
        );
        assert_eq!(inventory.quick_move_targets(3).unwrap(), vec![0]);
        assert_eq!(inventory.quick_move_targets(4).unwrap(), vec![1]);
        assert_eq!(inventory.quick_move_targets(5).unwrap(), vec![1]);
        assert_eq!(inventory.quick_move_targets(6).unwrap(), vec![1]);
        assert_eq!(
            inventory.quick_move_targets(7).unwrap(),
            (30..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(30).unwrap(),
            (3..30).collect::<Vec<_>>()
        );

        // Filled maps and materials target only their specialized input slot.
        // If that slot is already occupied at its item limit, there is no
        // fallback into the main-inventory/hotbar shuttle range.
        let mut occupied = open_generic_window(23, 3);
        occupied.windows.get_mut(&4).unwrap().container.slots[0] =
            ItemStack::new(filled_map_id, 1, 1);
        occupied.windows.get_mut(&4).unwrap().container.slots[3] =
            ItemStack::new(filled_map_id, 1, 1);
        assert_eq!(occupied.quick_move_targets(3).unwrap(), vec![0]);
        let packet = occupied
            .click(3, 0, SlotClickAction::QuickMove, false, &[0])
            .unwrap();
        assert!(packet.changed_slots.is_empty());
        assert_eq!(occupied.window(4).unwrap().container.slots[3].count, 1);

        // Cartography output is server-computed from the actual map state.
        // Do not predict output extraction or consume the input stacks locally.
        let mut output = open_generic_window(23, 3);
        output.windows.get_mut(&4).unwrap().container.slots[2] =
            ItemStack::new(filled_map_id, 1, 1);
        let targets = output.quick_move_targets(2).unwrap();
        let packet = output
            .click(2, 0, SlotClickAction::QuickMove, false, &targets)
            .unwrap();
        assert!(packet.changed_slots.is_empty());
        assert_eq!(output.window(4).unwrap().container.slots[2].count, 1);
    }

    #[test]
    fn cartography_quick_move_rejects_wrong_layout_and_invalid_sources() {
        let mut wrong_layout = open_generic_window(23, 3);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(38);
        assert!(matches!(
            wrong_layout.cartography_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 23,
                expected_slots: 39,
                actual_slots: 38
            })
        ));

        let inventory = open_generic_window(23, 3);
        assert!(matches!(
            inventory.cartography_quick_move_targets(39),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 39,
                slot_count: 39,
                ..
            })
        ));
        assert!(matches!(
            inventory.cartography_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: -1,
                slot_count: 39,
                ..
            })
        ));
    }

    #[test]
    fn loom_menu_applies_vanilla_layout_and_item_class_rules() {
        let inventory = open_generic_window(18, 4);
        let window = inventory.window(4).unwrap();
        assert_eq!(window.inventory_type_key.as_deref(), Some("minecraft:loom"));
        assert_eq!(window.container.slots.len(), 40);

        let banner = ItemStack::new(super::vanilla_item_id("white_banner").unwrap(), 1, 16);
        let dye = ItemStack::new(super::vanilla_item_id("red_dye").unwrap(), 1, 64);
        let pattern = ItemStack::new(
            super::vanilla_item_id("creeper_banner_pattern").unwrap(),
            1,
            1,
        );
        let stone = ItemStack::new(super::vanilla_item_id("stone").unwrap(), 1, 64);
        assert!(window.container.rules[0].can_insert_stack(&banner));
        assert!(!window.container.rules[0].can_insert_stack(&dye));
        assert!(window.container.rules[1].can_insert_stack(&dye));
        assert!(!window.container.rules[1].can_insert_stack(&banner));
        assert!(window.container.rules[2].can_insert_stack(&pattern));
        assert!(!window.container.rules[2].can_insert_stack(&stone));
        assert!(!window.container.rules[3].can_take);
        assert!(!window.container.rules[3].can_insert);
    }

    #[test]
    fn loom_quick_move_routes_classify_items_and_preserve_vanilla_ranges() {
        let mut inventory = open_generic_window(18, 4);
        let banner_id = super::vanilla_item_id("white_banner").unwrap();
        let dye_id = super::vanilla_item_id("red_dye").unwrap();
        let pattern_id = super::vanilla_item_id("creeper_banner_pattern").unwrap();
        let stone_id = super::vanilla_item_id("stone").unwrap();
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(banner_id, 1, 16);
            window.container.slots[1] = ItemStack::new(dye_id, 1, 64);
            window.container.slots[2] = ItemStack::new(pattern_id, 1, 1);
            window.container.slots[3] = ItemStack::new(banner_id, 1, 16);
            window.container.slots[34] = ItemStack::new(banner_id, 1, 16);
            window.container.slots[35] = ItemStack::new(dye_id, 1, 64);
            window.container.slots[36] = ItemStack::new(pattern_id, 1, 1);
            window.container.slots[30] = ItemStack::new(stone_id, 4, 64);
            window.container.slots[31] = ItemStack::new(stone_id, 4, 64);
        }

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (4..40).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(1).unwrap(),
            (4..40).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(2).unwrap(),
            (4..40).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(3).unwrap(),
            (4..40).rev().collect::<Vec<_>>()
        );
        assert_eq!(inventory.quick_move_targets(34).unwrap(), vec![0]);
        assert_eq!(inventory.quick_move_targets(35).unwrap(), vec![1]);
        assert_eq!(inventory.quick_move_targets(36).unwrap(), vec![2]);
        assert_eq!(
            inventory.quick_move_targets(30).unwrap(),
            (31..40).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(31).unwrap(),
            (4..31).collect::<Vec<_>>()
        );

        // A compatible banner fills the selected input slot; that input then
        // returns to the first player slot in forward inventory order.
        let banner_targets = inventory.quick_move_targets(34).unwrap();
        let to_loom = inventory
            .click(34, 0, SlotClickAction::QuickMove, false, &banner_targets)
            .unwrap();
        assert!(
            to_loom
                .changed_slots
                .iter()
                .any(|change| { change.slot == 34 && change.stack.is_empty() })
        );
        assert_eq!(inventory.window(4).unwrap().container.slots[0].count, 2);
        let input_targets = inventory.quick_move_targets(0).unwrap();
        let from_loom = inventory
            .click(0, 0, SlotClickAction::QuickMove, false, &input_targets)
            .unwrap();
        assert!(
            from_loom
                .changed_slots
                .iter()
                .any(|change| { change.slot == 0 && change.stack.is_empty() })
        );
        assert_eq!(inventory.window(4).unwrap().container.slots[4].count, 2);

        // Output changes are driven by the selected pattern and the server's
        // component result; do not predict taking or consuming its inputs.
        let result_targets = inventory.quick_move_targets(3).unwrap();
        let result_packet = inventory
            .click(3, 0, SlotClickAction::QuickMove, false, &result_targets)
            .unwrap();
        assert!(result_packet.changed_slots.is_empty());
        assert_eq!(inventory.window(4).unwrap().container.slots[3].count, 1);

        // Banner QUICK_MOVE targets only the BannerSlot: it must not fall back
        // to a different inventory section when that predicate rejects it.
        let mut occupied = open_generic_window(18, 4);
        occupied.windows.get_mut(&4).unwrap().container.slots[0] =
            ItemStack::new(super::vanilla_item_id("red_banner").unwrap(), 1, 16);
        occupied.windows.get_mut(&4).unwrap().container.slots[34] =
            ItemStack::new(banner_id, 1, 16);
        assert_eq!(occupied.quick_move_targets(34).unwrap(), vec![0]);
        let packet = occupied
            .click(34, 0, SlotClickAction::QuickMove, false, &[0])
            .unwrap();
        assert!(packet.changed_slots.is_empty());
        assert_eq!(occupied.window(4).unwrap().container.slots[34].count, 1);
    }

    #[test]
    fn loom_quick_move_rejects_wrong_layout_and_invalid_sources() {
        let mut wrong_layout = open_generic_window(18, 4);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(39);
        assert!(matches!(
            wrong_layout.loom_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 18,
                expected_slots: 40,
                actual_slots: 39
            })
        ));

        let inventory = open_generic_window(18, 4);
        assert!(matches!(
            inventory.loom_quick_move_targets(40),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 40,
                slot_count: 40,
                ..
            })
        ));
        assert!(matches!(
            inventory.loom_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: -1,
                slot_count: 40,
                ..
            })
        ));
    }

    #[test]
    fn merchant_menu_applies_vanilla_layout_and_defers_trade_output() {
        let inventory = open_generic_window(19, 3);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:merchant")
        );
        assert_eq!(window.container.slots.len(), 39);
        assert!(window.container.rules[0].can_insert_stack(&ItemStack::new(
            super::vanilla_item_id("stone").unwrap(),
            1,
            64
        )));
        assert!(window.container.rules[1].can_insert_stack(&ItemStack::new(
            super::vanilla_item_id("dirt").unwrap(),
            1,
            64
        )));
        assert!(!window.container.rules[2].can_take);
        assert!(!window.container.rules[2].can_insert);
    }

    #[test]
    fn merchant_quick_move_routes_follow_vanilla_source_logic() {
        let mut inventory = open_generic_window(19, 3);
        let stone_id = super::vanilla_item_id("stone").unwrap();
        let dirt_id = super::vanilla_item_id("dirt").unwrap();
        let emerald_id = super::vanilla_item_id("emerald").unwrap();
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(stone_id, 4, 64);
            window.container.slots[1] = ItemStack::new(dirt_id, 7, 64);
            window.container.slots[2] = ItemStack::new(emerald_id, 2, 64);
        }

        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(1).unwrap(),
            (3..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(2).unwrap(),
            (3..39).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(3).unwrap(),
            (30..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(29).unwrap(),
            (30..39).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(30).unwrap(),
            (3..30).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.quick_move_targets(38).unwrap(),
            (3..30).collect::<Vec<_>>()
        );

        // The server's MerchantScreenHandler does not shift-click player
        // stacks into the trade inputs. It only shuttles main inventory and
        // hotbar items between their respective sections.
        assert!(
            inventory
                .quick_move_targets(3)
                .unwrap()
                .iter()
                .all(|slot| *slot >= 30),
            "main-inventory QUICK_MOVE must target only the hotbar"
        );

        // The trade output is computed and consumed by the server. The client
        // still sends the vanilla click, but must not fabricate local output
        // movement or consume a trade based on incomplete offer state.
        let output_targets = inventory.quick_move_targets(2).unwrap();
        let packet = inventory
            .click(2, 0, SlotClickAction::QuickMove, false, &output_targets)
            .unwrap();
        assert!(packet.changed_slots.is_empty());
        assert_eq!(inventory.window(4).unwrap().container.slots[2].count, 2);
    }

    #[test]
    fn merchant_quick_craft_drag_is_rejected_but_direct_input_pickup_works() {
        let mut inventory = open_generic_window(19, 3);
        let stone_id = super::vanilla_item_id("stone").unwrap();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": -1,
                    "slot": -1,
                    "item": plain_stack(16, stone_id)
                }),
            )
            .unwrap();

        for (slot, button) in [(-999, 0), (0, 1), (-999, 2)] {
            let packet = inventory
                .click(slot, button, SlotClickAction::QuickCraft, false, &[])
                .unwrap();
            assert!(
                packet.changed_slots.is_empty(),
                "MerchantScreenHandler forbids Quick Craft at every stage"
            );
            assert_eq!(packet.cursor.item_id, stone_id);
            assert_eq!(packet.cursor.count, 16);
        }
        assert!(inventory.window(4).unwrap().container.slots[0].is_empty());

        // The source handler's blanket canInsertIntoSlot(false) only blocks
        // Quick Craft; the ordinary Slot at trade input 0 still accepts items.
        let pickup = inventory
            .click(0, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert!(pickup.cursor.is_empty());
        assert_eq!(
            inventory.window(4).unwrap().container.slots[0].item_id,
            stone_id
        );
        assert_eq!(inventory.window(4).unwrap().container.slots[0].count, 16);
    }

    #[test]
    fn merchant_quick_move_rejects_wrong_layout_and_invalid_sources() {
        let mut wrong_layout = open_generic_window(19, 3);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(38);
        assert!(matches!(
            wrong_layout.merchant_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 19,
                expected_slots: 39,
                actual_slots: 38
            })
        ));

        let inventory = open_generic_window(19, 3);
        assert!(matches!(
            inventory.merchant_quick_move_targets(39),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 39,
                slot_count: 39,
                ..
            })
        ));
        assert!(matches!(
            inventory.merchant_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: -1,
                slot_count: 39,
                ..
            })
        ));
    }

    #[test]
    fn brewing_stand_menu_applies_vanilla_slot_rules() {
        let inventory = open_generic_window(11, 5);
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:brewing_stand")
        );
        assert_eq!(window.container.slots.len(), 41);

        let potion_items = [
            super::vanilla_item_id("potion").unwrap(),
            super::vanilla_item_id("splash_potion").unwrap(),
            super::vanilla_item_id("lingering_potion").unwrap(),
            super::vanilla_item_id("glass_bottle").unwrap(),
        ];
        for rule in window.container.rules.iter().take(3) {
            assert_eq!(rule.max_count, 1);
            for item_id in potion_items {
                assert!(rule.can_insert_stack(&ItemStack::new(item_id, 1, 64)));
            }
            assert!(!rule.can_insert_stack(&ItemStack::new(
                super::vanilla_item_id("stone").unwrap(),
                1,
                64
            )));
        }

        let ingredients = super::vanilla_brewing_ingredient_item_ids();
        assert_eq!(ingredients.len(), 21);
        for item_id in ingredients {
            assert!(window.container.rules[3].can_insert_stack(&ItemStack::new(*item_id, 1, 64)));
        }
        assert!(!window.container.rules[3].can_insert_stack(&ItemStack::new(
            super::vanilla_item_id("cobblestone").unwrap(),
            1,
            64
        )));

        let blaze_powder = super::vanilla_item_id("blaze_powder").unwrap();
        assert!(window.container.rules[4].can_insert_stack(&ItemStack::new(blaze_powder, 1, 64)));
        assert!(!window.container.rules[4].can_insert_stack(&ItemStack::new(
            super::vanilla_item_id("redstone").unwrap(),
            1,
            64
        )));
    }

    #[test]
    fn brewing_stand_quick_move_routes_follow_vanilla_item_categories() {
        let mut inventory = open_generic_window(11, 5);
        let window = inventory.windows.get_mut(&4).unwrap();
        let blaze_powder = super::vanilla_item_id("blaze_powder").unwrap();
        let redstone = super::vanilla_item_id("redstone").unwrap();
        let potion = super::vanilla_item_id("potion").unwrap();
        let glass_bottle = super::vanilla_item_id("glass_bottle").unwrap();
        let cobblestone = super::vanilla_item_id("cobblestone").unwrap();
        let dirt = super::vanilla_item_id("dirt").unwrap();

        window.container.slots[0] = ItemStack::new(potion, 1, 1);
        window.container.slots[4] = ItemStack::new(blaze_powder, 1, 64);
        window.container.slots[5] = ItemStack::new(blaze_powder, 3, 64);
        window.container.slots[6] = ItemStack::new(redstone, 4, 64);
        window.container.slots[7] = ItemStack::new(potion, 2, 1);
        window.container.slots[8] = ItemStack::new(glass_bottle, 3, 64);
        window.container.slots[9] = ItemStack::new(cobblestone, 5, 64);
        window.container.slots[32] = ItemStack::new(dirt, 2, 64);

        assert_eq!(
            inventory.brewing_stand_quick_move_targets(0).unwrap(),
            (5..41).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(5).unwrap(),
            vec![4],
            "a partially empty FuelSlot accepts Blaze Powder and short-circuits ingredient fallback"
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(6).unwrap(),
            vec![3]
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(7).unwrap(),
            vec![0, 1, 2]
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(8).unwrap(),
            vec![0, 1, 2]
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(9).unwrap(),
            (32..41).collect::<Vec<_>>()
        );
        assert_eq!(
            inventory.brewing_stand_quick_move_targets(32).unwrap(),
            (5..32).collect::<Vec<_>>()
        );
    }

    #[test]
    fn brewing_stand_quick_move_prediction_obeys_fuel_fallback_and_bottle_caps() {
        let mut inventory = open_generic_window(11, 5);
        let blaze_powder = super::vanilla_item_id("blaze_powder").unwrap();
        let glass_bottle = super::vanilla_item_id("glass_bottle").unwrap();

        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[4] = ItemStack::new(blaze_powder, 64, 64);
            window.container.slots[32] = ItemStack::new(blaze_powder, 2, 64);
            window.container.slots[33] = ItemStack::new(glass_bottle, 3, 64);
        }

        // A partially full FuelSlot consumes only the available room and
        // short-circuits the ingredient fallback, leaving the source remainder.
        let mut partial_fuel = open_generic_window(11, 5);
        {
            let window = partial_fuel.windows.get_mut(&4).unwrap();
            window.container.slots[4] = ItemStack::new(blaze_powder, 60, 64);
            window.container.slots[32] = ItemStack::new(blaze_powder, 10, 64);
        }
        let partial_targets = partial_fuel.quick_move_targets(32).unwrap();
        assert_eq!(partial_targets, vec![4]);
        partial_fuel
            .click(32, 0, SlotClickAction::QuickMove, false, &partial_targets)
            .unwrap();
        let partial_window = partial_fuel.window(4).unwrap();
        assert_eq!(partial_window.container.slots[4].count, 64);
        assert!(partial_window.container.slots[3].is_empty());
        assert_eq!(partial_window.container.slots[32].count, 6);

        // A completely full FuelSlot cannot accept anything, so Vanilla
        // falls back to the ingredient slot for the same Blaze Powder item.
        let fuel_fallback_targets = inventory.quick_move_targets(32).unwrap();
        assert_eq!(fuel_fallback_targets, vec![3]);
        inventory
            .click(
                32,
                0,
                SlotClickAction::QuickMove,
                false,
                &fuel_fallback_targets,
            )
            .unwrap();
        assert_eq!(
            inventory.window(4).unwrap().container.slots[3].item_id,
            blaze_powder,
            "full fuel slot falls through to the ingredient slot for Blaze Powder"
        );
        assert_eq!(inventory.window(4).unwrap().container.slots[3].count, 2);
        assert!(inventory.window(4).unwrap().container.slots[32].is_empty());

        let bottle_targets = inventory.quick_move_targets(33).unwrap();
        assert_eq!(bottle_targets, vec![0, 1, 2]);
        inventory
            .click(33, 0, SlotClickAction::QuickMove, false, &bottle_targets)
            .unwrap();
        let window = inventory.window(4).unwrap();
        for stack in &window.container.slots[..3] {
            assert_eq!(stack.item_id, glass_bottle);
            assert_eq!(stack.count, 1);
        }
        assert!(window.container.slots[33].is_empty());

        // Brewing Stand inputs return to PlayerInventory in reverse menu-slot
        // order: hotbar.8 (window slot 40) is considered before every other
        // player slot. This verifies the insertion result, not just the route.
        let return_targets = inventory.quick_move_targets(0).unwrap();
        assert_eq!(return_targets, (5..41).rev().collect::<Vec<_>>());
        let return_packet = inventory
            .click(0, 0, SlotClickAction::QuickMove, false, &return_targets)
            .unwrap();
        assert!(
            return_packet
                .changed_slots
                .iter()
                .any(|entry| { entry.slot == 0 && entry.stack.is_empty() })
        );
        assert!(return_packet.changed_slots.iter().any(|entry| {
            entry.slot == 40 && entry.stack.item_id == glass_bottle && entry.stack.count == 1
        }));
        let returned_window = inventory.window(4).unwrap();
        assert!(returned_window.container.slots[0].is_empty());
        assert_eq!(returned_window.container.slots[40].item_id, glass_bottle);
        assert_eq!(returned_window.container.slots[40].count, 1);
    }

    #[test]
    fn brewing_stand_routes_reject_wrong_layout_and_invalid_sources() {
        let mut wrong_layout = open_generic_window(11, 5);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(40);
        assert!(matches!(
            wrong_layout.brewing_stand_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 11,
                expected_slots: 41,
                actual_slots: 40
            })
        ));

        let inventory = open_generic_window(11, 5);
        assert!(matches!(
            inventory.brewing_stand_quick_move_targets(41),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 41,
                slot_count: 41,
                ..
            })
        ));
        assert!(matches!(
            inventory.brewing_stand_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: -1,
                slot_count: 41,
                ..
            })
        ));
    }

    #[test]
    fn furnace_family_routes_each_slot_class_in_vanilla_order() {
        for (menu_id, menu_key) in [
            (10, "minecraft:blast_furnace"),
            (14, "minecraft:furnace"),
            (22, "minecraft:smoker"),
        ] {
            let inventory = open_generic_window(menu_id, 3);
            let window = inventory.window(4).unwrap();
            assert_eq!(window.inventory_type_key.as_deref(), Some(menu_key));
            assert_eq!(window.container.slots.len(), 39);

            assert_eq!(
                inventory
                    .furnace_quick_move_targets(0, false, false)
                    .unwrap(),
                (3..39).collect::<Vec<_>>()
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(1, false, false)
                    .unwrap(),
                (3..39).collect::<Vec<_>>()
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(2, false, false)
                    .unwrap(),
                (3..39).rev().collect::<Vec<_>>()
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(3, true, false)
                    .unwrap(),
                vec![0]
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(3, false, true)
                    .unwrap(),
                vec![1]
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(3, false, false)
                    .unwrap(),
                (30..39).collect::<Vec<_>>()
            );
            assert_eq!(
                inventory
                    .furnace_quick_move_targets(30, false, false)
                    .unwrap(),
                (3..30).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn furnace_generic_quick_move_requires_recipe_and_fuel_context() {
        let inventory = open_generic_window(14, 3);
        assert!(matches!(
            inventory.quick_move_targets(3),
            Err(super::InventoryRuntimeError::FurnaceKnowledgeUnavailable)
        ));
    }

    #[test]
    fn furnace_routes_reject_wrong_layout_and_out_of_range_source() {
        let mut wrong_layout = open_generic_window(14, 3);
        wrong_layout
            .windows
            .get_mut(&4)
            .unwrap()
            .container
            .slots
            .truncate(38);
        assert!(matches!(
            wrong_layout.furnace_quick_move_targets(0, false, false),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 14,
                expected_slots: 39,
                actual_slots: 38
            })
        ));

        let inventory = open_generic_window(14, 3);
        assert!(matches!(
            inventory.furnace_quick_move_targets(39, false, false),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 39,
                slot_count: 39,
                ..
            })
        ));
    }

    #[test]
    fn furnace_slot_rules_gate_input_and_fuel_until_server_knowledge_is_ready() {
        let mut inventory = open_generic_window(14, 3);
        let window = inventory.window(4).unwrap();
        assert!(!window.container.rules[0].can_insert);
        assert!(!window.container.rules[1].can_insert);
        assert!(!window.container.rules[2].can_insert);

        let iron_ore = super::vanilla_item_id("iron_ore").unwrap();
        let coal = super::vanilla_item_id("coal").unwrap();
        let stone = super::vanilla_item_id("stone").unwrap();
        let smeltable = HashSet::from([iron_ore]);
        let fuels = HashSet::from([coal]);
        inventory.set_furnace_slot_rules(Some(&smeltable), None);
        let window = inventory.window(4).unwrap();
        assert!(window.container.rules[0].can_insert_stack(&ItemStack::new(iron_ore, 1, 64)));
        assert!(!window.container.rules[0].can_insert_stack(&ItemStack::new(stone, 1, 64)));
        assert!(!window.container.rules[1].can_insert);

        inventory.set_furnace_slot_rules(Some(&smeltable), Some(&fuels));
        let window = inventory.window(4).unwrap();
        let fuel_rule = &window.container.rules[1];
        assert!(fuel_rule.can_insert_stack(&ItemStack::new(coal, 1, 64)));
        assert!(fuel_rule.can_insert_stack(&ItemStack::new(
            super::vanilla_item_id("bucket").unwrap(),
            1,
            16
        )));
        assert!(!fuel_rule.can_insert_stack(&ItemStack::new(iron_ore, 1, 64)));
        assert!(!window.container.rules[2].can_insert_stack(&ItemStack::new(stone, 1, 64)));
        assert!(window.container.rules[3].can_insert_stack(&ItemStack::new(stone, 1, 64)));
        assert_eq!(
            fuel_rule.max_count_by_item,
            Some((super::vanilla_item_id("bucket").unwrap(), 1))
        );

        // Exercise the actual click predictor, not just the exposed rule flags.
        let mut invalid_input = inventory.clone();
        invalid_input
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 4,
                    "slot": -1,
                    "item": plain_stack(1, stone)
                }),
            )
            .unwrap();
        let (input_rejected, input_packet) = invalid_input
            .predict_click(0, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert!(input_packet.changed_slots.is_empty());
        assert_eq!(input_packet.cursor.item_id, stone);
        assert_eq!(input_rejected.cursor().item_id, stone);
        assert!(input_rejected.window(4).unwrap().container.slots[0].is_empty());

        let (fuel_rejected, fuel_packet) = invalid_input
            .predict_click(1, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert!(fuel_packet.changed_slots.is_empty());
        assert_eq!(fuel_packet.cursor.item_id, stone);
        assert!(fuel_rejected.window(4).unwrap().container.slots[1].is_empty());

        let mut valid_input = inventory.clone();
        valid_input
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 4,
                    "slot": -1,
                    "item": plain_stack(2, iron_ore)
                }),
            )
            .unwrap();
        let (input_accepted, input_packet) = valid_input
            .predict_click(0, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert_eq!(input_packet.changed_slots.len(), 1);
        assert_eq!(input_packet.changed_slots[0].slot, 0);
        assert_eq!(input_packet.changed_slots[0].stack.count, 2);
        assert!(input_packet.cursor.is_empty());
        assert_eq!(
            input_accepted.window(4).unwrap().container.slots[0].count,
            2
        );
        assert!(valid_input.window(4).unwrap().container.slots[0].is_empty());

        let mut valid_fuel = inventory.clone();
        valid_fuel
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 4,
                    "slot": -1,
                    "item": plain_stack(3, coal)
                }),
            )
            .unwrap();
        let (fuel_accepted, fuel_packet) = valid_fuel
            .predict_click(1, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert_eq!(fuel_packet.changed_slots.len(), 1);
        assert_eq!(fuel_packet.changed_slots[0].slot, 1);
        assert_eq!(fuel_accepted.window(4).unwrap().container.slots[1].count, 3);
        assert!(fuel_packet.cursor.is_empty());

        let mut bucket_cursor = inventory.clone();
        bucket_cursor
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 4,
                    "slot": -1,
                    "item": plain_stack(2, super::vanilla_item_id("bucket").unwrap())
                }),
            )
            .unwrap();
        let (bucket_fuel, bucket_packet) = bucket_cursor
            .predict_click(1, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        assert_eq!(bucket_fuel.window(4).unwrap().container.slots[1].count, 1);
        assert_eq!(bucket_packet.cursor.count, 1);
    }

    #[test]
    fn furnace_slots_disable_output_insert_and_limit_empty_bucket() {
        let inventory = open_generic_window(14, 3);
        let window = inventory.window(4).unwrap();
        assert!(!window.container.rules[2].can_insert);
        assert_eq!(
            window.container.rules[1].max_count_by_item,
            Some((super::vanilla_item_id("bucket").unwrap(), 1))
        );
    }

    #[test]
    fn quick_move_does_not_guess_routes_for_specialized_handlers() {
        let inventory = open_generic_window(25, 3);
        assert!(matches!(
            inventory.generic_container_quick_move_targets(0),
            Err(super::InventoryRuntimeError::UnsupportedQuickMoveHandler(
                Some(25)
            ))
        ));
    }

    #[test]
    fn quick_move_rejects_uninitialized_layout_and_out_of_range_source() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 2,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        assert!(matches!(
            inventory.generic_container_quick_move_targets(0),
            Err(super::InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: 2,
                expected_slots: 63,
                actual_slots: 0
            })
        ));

        let inventory = open_generic_window(2, 27);
        assert!(matches!(
            inventory.generic_container_quick_move_targets(63),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                window_id: 4,
                slot: 63,
                slot_count: 63
            })
        ));
        assert!(matches!(
            inventory.generic_container_quick_move_targets(-1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                window_id: 4,
                slot: -1,
                slot_count: 63
            })
        ));
    }

    #[test]
    fn quick_move_is_not_available_for_player_inventory_screen() {
        let inventory = InventoryRuntime::default();
        assert!(matches!(
            inventory.generic_container_quick_move_targets(0),
            Err(super::InventoryRuntimeError::NoActiveWindow)
        ));
    }

    #[test]
    fn out_of_range_player_slot_update_is_rejected_without_mutation() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 7,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let result = inventory.apply_packet(
            "set_slot",
            &json!({
                "windowId": 0,
                "stateId": 8,
                "slot": 46,
                "item": stack(1, 5)
            }),
        );
        assert!(matches!(
            result,
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                window_id: 0,
                slot: 46,
                slot_count: 46
            })
        ));
        assert_eq!(inventory.player().revision, 7);
        assert!(inventory.player().slots[45].is_empty());
    }

    #[test]
    fn out_of_range_active_window_slot_update_is_rejected_without_mutation() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 7,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 11,
                    "items": vec![json!({ "itemCount": 0 }); 63],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let result = inventory.apply_packet(
            "set_slot",
            &json!({
                "windowId": 7,
                "stateId": 12,
                "slot": 63,
                "item": stack(1, 5)
            }),
        );
        assert!(matches!(
            result,
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                window_id: 7,
                slot: 63,
                slot_count: 63
            })
        ));
        let window = inventory.window(7).unwrap();
        assert_eq!(window.container.revision, 11);
        assert!(window.container.slots[62].is_empty());
    }

    #[test]
    fn malformed_full_sync_slot_counts_are_rejected_without_mutation() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 7,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        let result = inventory.apply_packet(
            "window_items",
            &json!({
                "windowId": 0,
                "stateId": 8,
                "items": vec![json!({ "itemCount": 0 }); 45],
                "carriedItem": { "itemCount": 0 }
            }),
        );
        assert!(matches!(
            result,
            Err(super::InventoryRuntimeError::InvalidSlotCount {
                window_id: 0,
                expected: 46,
                actual: 45
            })
        ));
        assert_eq!(inventory.player().revision, 7);
        assert_eq!(inventory.player().slots.len(), 46);
    }

    #[test]
    fn cursor_updates_are_independent_of_container_slot_updates() {
        let mut inventory = InventoryRuntime::default();
        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": -1,
                        "stateId": 3,
                        "slot": -1,
                        "item": stack(2, 6)
                    }),
                )
                .unwrap(),
            InventoryUpdate::CursorChanged
        );
        assert_eq!(inventory.cursor().item_id, 6);
        assert_eq!(inventory.cursor().count, 2);
        assert_eq!(inventory.player().cursor.item_id, 6);
        assert_eq!(inventory.player().cursor.count, 2);

        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 7,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 4,
                    "items": vec![json!({ "itemCount": 0 }); 63],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 5,
                    "slot": -1,
                    "item": stack(3, 14)
                }),
            )
            .unwrap();
        assert_eq!(inventory.cursor().item_id, 14);
        assert_eq!(inventory.player().cursor.item_id, 14);
        assert_eq!(inventory.window(7).unwrap().container.cursor.item_id, 14);
    }
}

#[cfg(test)]
mod action_reconciliation_tests {
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::{
        InventoryActionInvalidation, InventoryActionResolution, InventoryRuntime, InventoryUpdate,
        ItemEntityRemovalCause, ItemEntityRemovedEvent, PredictedDropResolution,
    };
    use crate::player::inventory::{ItemStack, SlotClickAction};

    fn open_lectern_window() -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 17,
                    "windowTitle": { "text": "Lectern" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": [json!({ "itemCount": 0 })],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    fn wire_stack(count: i64, item_id: i64) -> serde_json::Value {
        if count == 0 {
            json!({ "itemCount": 0 })
        } else {
            json!({ "itemCount": count, "itemId": item_id })
        }
    }

    fn player_inventory(revision: i64) -> InventoryRuntime {
        let mut items = vec![wire_stack(0, 0); 46];
        items[36] = wire_stack(5, 1);
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": revision,
                    "items": items,
                    "carriedItem": wire_stack(0, 0)
                }),
            )
            .unwrap();
        inventory
    }

    fn predicted_pickup(inventory: &InventoryRuntime) -> (InventoryRuntime, u64) {
        let (mut predicted, packet) = inventory
            .predict_click(36, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        let action_id = predicted
            .register_predicted_action(inventory, &packet)
            .unwrap()
            .expect("pickup changes the source slot and cursor");
        (predicted, action_id)
    }

    #[test]
    fn action_is_confirmed_only_after_slot_and_cursor_are_authoritative() {
        let inventory = player_inventory(1);
        let (mut predicted, action_id) = predicted_pickup(&inventory);
        assert_eq!(predicted.pending_action_ids(), vec![action_id]);

        assert_eq!(
            predicted
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": -1,
                        "stateId": 0,
                        "slot": -1,
                        "item": wire_stack(5, 1)
                    }),
                )
                .unwrap(),
            InventoryUpdate::CursorChanged
        );
        assert_eq!(predicted.pending_action_ids(), vec![action_id]);
        assert_eq!(
            predicted
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 0,
                        "stateId": 2,
                        "slot": 36,
                        "item": wire_stack(0, 0)
                    }),
                )
                .unwrap(),
            InventoryUpdate::SlotChanged {
                window_id: 0,
                slot: 36
            }
        );

        assert!(predicted.pending_action_ids().is_empty());
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Confirmed);
        assert!(events[0].mismatched_slots.is_empty());
    }

    #[test]
    fn mismatching_slot_and_cursor_updates_correct_only_observed_fields() {
        let inventory = player_inventory(1);
        let (mut predicted, action_id) = predicted_pickup(&inventory);

        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": 0,
                    "stateId": 2,
                    "slot": 36,
                    "item": wire_stack(5, 1)
                }),
            )
            .unwrap();

        assert_eq!(predicted.pending_action_ids(), vec![action_id]);
        assert!(!predicted.needs_authoritative_resync());
        assert_eq!(predicted.hotbar_slot(0).unwrap().count, 5);
        assert_eq!(predicted.cursor().count, 5);
        assert!(predicted.take_action_events().is_empty());

        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": wire_stack(0, 0)
                }),
            )
            .unwrap();

        assert!(predicted.pending_action_ids().is_empty());
        assert!(!predicted.needs_authoritative_resync());
        assert_eq!(predicted.hotbar_slot(0).unwrap().count, 5);
        assert!(predicted.cursor().is_empty());
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Corrected);
        assert_eq!(events[0].mismatched_slots, vec![36]);
        assert!(events[0].cursor_mismatch);
    }

    #[test]
    fn stale_set_slot_and_full_content_do_not_rewind_revision_or_items() {
        let mut inventory = player_inventory(5);
        assert_eq!(
            inventory
                .apply_packet(
                    "set_slot",
                    &json!({
                        "windowId": 0,
                        "stateId": 4,
                        "slot": 36,
                        "item": wire_stack(1, 2)
                    }),
                )
                .unwrap(),
            InventoryUpdate::Ignored
        );
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 1);
        assert_eq!(inventory.player().revision, 5);

        let mut stale_items = vec![wire_stack(0, 0); 46];
        stale_items[36] = wire_stack(1, 2);
        assert_eq!(
            inventory
                .apply_packet(
                    "window_items",
                    &json!({
                        "windowId": 0,
                        "stateId": 3,
                        "items": stale_items,
                        "carriedItem": wire_stack(0, 0)
                    }),
                )
                .unwrap(),
            InventoryUpdate::Ignored
        );
        assert_eq!(inventory.hotbar_slot(0).unwrap().item_id, 1);
        assert_eq!(inventory.player().revision, 5);
    }

    #[test]
    fn replacing_a_window_invalidates_and_rolls_back_its_pending_action() {
        let mut inventory = player_inventory(1);
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 7,
                    "inventoryType": 2,
                    "windowTitle": { "text": "Chest" }
                }),
            )
            .unwrap();
        let mut items = vec![wire_stack(0, 0); 63];
        items[54] = wire_stack(3, 4);
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 7,
                    "stateId": 1,
                    "items": items,
                    "carriedItem": wire_stack(0, 0)
                }),
            )
            .unwrap();

        let (mut predicted, packet) = inventory
            .predict_click(54, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        let action_id = predicted
            .register_predicted_action(&inventory, &packet)
            .unwrap()
            .unwrap();
        assert!(predicted.window(7).unwrap().container.slots[54].is_empty());
        assert_eq!(predicted.cursor().count, 3);

        predicted
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 8,
                    "inventoryType": 2,
                    "windowTitle": { "text": "Replacement" }
                }),
            )
            .unwrap();
        assert_eq!(predicted.opened_window(), Some(8));
        assert!(predicted.window(7).is_none());
        assert!(predicted.cursor().is_empty());
        assert!(predicted.pending_action_ids().is_empty());
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Invalidated);
        assert_eq!(
            events[0].reason,
            Some(InventoryActionInvalidation::WindowReplaced)
        );
    }

    #[test]
    fn draining_action_events_expires_silent_predictions_without_rollback() {
        let inventory = player_inventory(1);
        let (mut predicted, action_id) = predicted_pickup(&inventory);
        predicted.pending_actions[0].deadline = Instant::now() - Duration::from_secs(1);

        assert_eq!(predicted.pending_action_ids(), vec![action_id]);
        let events = predicted.take_action_events();
        assert!(predicted.pending_action_ids().is_empty());
        assert!(!predicted.needs_authoritative_resync());
        assert!(predicted.hotbar_slot(0).unwrap().is_empty());
        assert_eq!(predicted.cursor().count, 5);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Unconfirmed);
        assert_eq!(events[0].reason, Some(InventoryActionInvalidation::Timeout));

        let mut items = vec![wire_stack(0, 0); 46];
        items[36] = wire_stack(5, 1);
        predicted
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 2,
                    "items": items,
                    "carriedItem": wire_stack(0, 0)
                }),
            )
            .unwrap();
        assert!(!predicted.needs_authoritative_resync());
    }

    #[test]
    fn later_cursor_update_does_not_reject_an_earlier_click_prediction() {
        let inventory = player_inventory(1);
        let (mut predicted, first_action_id) = predicted_pickup(&inventory);
        let (mut next_prediction, second_packet) = predicted
            .predict_click(35, 0, SlotClickAction::Pickup, false, &[])
            .unwrap();
        let second_action_id = next_prediction
            .register_predicted_action(&predicted, &second_packet)
            .unwrap()
            .unwrap();
        predicted = next_prediction;

        // The second click's empty cursor update supersedes the first click's
        // non-empty cursor value. It must correlate with action 2, not be
        // misclassified as a rejection of action 1.
        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": wire_stack(0, 0)
                }),
            )
            .unwrap();

        assert!(!predicted.needs_authoritative_resync());
        assert!(predicted.pending_action_ids().contains(&first_action_id));
        assert!(predicted.pending_action_ids().contains(&second_action_id));
        assert!(predicted.take_action_events().is_empty());

        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": 0,
                    "stateId": 2,
                    "slot": 35,
                    "item": wire_stack(5, 1)
                }),
            )
            .unwrap();
        assert!(predicted.pending_action_ids().contains(&first_action_id));
        assert!(!predicted.pending_action_ids().contains(&second_action_id));
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, second_action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Confirmed);
    }

    #[test]
    fn superseded_same_slot_predictions_keep_final_authoritative_state() {
        let inventory = player_inventory(1);
        let (after_first, first_action_id) = predicted_pickup(&inventory);

        // The second click right-places one item back into the same slot. Its
        // prediction therefore supersedes the first click's intermediate
        // empty-slot value while continuing to depend on the first cursor
        // value.
        let (mut after_second, second_packet) = after_first
            .predict_click(36, 1, SlotClickAction::Pickup, false, &[])
            .unwrap();
        let second_action_id = after_second
            .register_predicted_action(&after_first, &second_packet)
            .unwrap()
            .expect("the right-click changes the same slot and cursor");
        assert_eq!(second_packet.changed_slots.len(), 1);
        assert_eq!(second_packet.changed_slots[0].slot, 36);
        assert_eq!(second_packet.changed_slots[0].stack.count, 1);
        assert_eq!(second_packet.cursor.count, 4);

        // Model a server that only emits the final value for the shared slot
        // and cursor. This can happen when intermediate mutations are batched
        // before a screen-handler synchronization pass.
        after_second
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": 0,
                    "stateId": 2,
                    "slot": 36,
                    "item": wire_stack(1, 1)
                }),
            )
            .unwrap();
        after_second
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": wire_stack(4, 1)
                }),
            )
            .unwrap();

        assert_eq!(after_second.hotbar_slot(0).unwrap().count, 1);
        assert_eq!(after_second.cursor().count, 4);
        assert_eq!(after_second.pending_action_ids(), vec![first_action_id]);
        let events = after_second.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, second_action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Confirmed);

        // A later complete sync still protects the server-authoritative final
        // state. The first action's intermediate state is no longer the live
        // state, so its unresolved record is corrected rather than rolling
        // back the newer slot/cursor values.
        let mut final_items = vec![wire_stack(0, 0); 46];
        final_items[36] = wire_stack(1, 1);
        after_second
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 2,
                    "items": final_items,
                    "carriedItem": wire_stack(4, 1)
                }),
            )
            .unwrap();

        let events = after_second.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, first_action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Corrected);
        assert_eq!(events[0].mismatched_slots, vec![36]);
        assert!(events[0].cursor_mismatch);
        assert_eq!(after_second.hotbar_slot(0).unwrap().count, 1);
        assert_eq!(after_second.cursor().count, 4);
        assert!(after_second.pending_action_ids().is_empty());
    }

    #[test]
    fn player_inventory_special_slot_updates_correlate_without_revision() {
        let inventory = player_inventory(1);
        let (mut predicted, action_id) = predicted_pickup(&inventory);

        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -2,
                    "stateId": 999,
                    "slot": 0,
                    "item": wire_stack(0, 0)
                }),
            )
            .unwrap();
        assert_eq!(predicted.pending_action_ids(), vec![action_id]);
        assert_eq!(predicted.player().revision, 1);
        assert!(predicted.hotbar_slot(0).unwrap().is_empty());

        predicted
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": -500,
                    "slot": -1,
                    "item": wire_stack(5, 1)
                }),
            )
            .unwrap();

        assert!(predicted.pending_action_ids().is_empty());
        assert_eq!(predicted.player().revision, 1);
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Confirmed);
    }

    #[test]
    fn full_sync_at_the_same_revision_can_reconcile_a_rejected_click() {
        let inventory = player_inventory(1);
        let (mut predicted, action_id) = predicted_pickup(&inventory);
        let mut authoritative_items = vec![wire_stack(0, 0); 46];
        authoritative_items[36] = wire_stack(5, 1);

        predicted
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 1,
                    "items": authoritative_items,
                    "carriedItem": wire_stack(0, 0)
                }),
            )
            .unwrap();

        assert!(predicted.pending_action_ids().is_empty());
        assert!(!predicted.needs_authoritative_resync());
        let events = predicted.take_action_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].resolution, InventoryActionResolution::Corrected);
        assert_eq!(events[0].mismatched_slots, vec![36]);
        assert!(events[0].cursor_mismatch);
        assert_eq!(predicted.hotbar_slot(0).unwrap().count, 5);
        assert!(predicted.cursor().is_empty());
    }

    fn predicted_drop_inventory(button: i8) -> (InventoryRuntime, u64, ItemStack) {
        let before = player_inventory(1);
        let (mut predicted, packet) = before
            .predict_click(36, button, SlotClickAction::Throw, false, &[])
            .unwrap();
        let dropped_count = if button == 0 { 1 } else { 5 };
        let dropped = ItemStack::new(1, dropped_count, 64);
        let action_id = predicted
            .register_predicted_action(&before, &packet)
            .unwrap()
            .expect("throw click creates a predicted slot/drop transition");
        (predicted, action_id, dropped)
    }

    #[test]
    fn predicted_drop_is_confirmed_by_nearby_item_entity_stack() {
        let (mut inventory, action_id, dropped) = predicted_drop_inventory(0);
        assert_eq!(inventory.pending_drop_prediction_count(), 1);
        assert_eq!(inventory.player.pending_drops, vec![dropped.clone()]);

        inventory.observe_item_entity_stack(
            77,
            &dropped,
            [1.0, 64.0, 1.0],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );

        assert_eq!(inventory.pending_drop_prediction_count(), 0);
        assert!(inventory.player.pending_drops.is_empty());
        let events = inventory.take_drop_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].entity_id, Some(77));
        assert_eq!(events[0].resolution, PredictedDropResolution::Observed);
        assert_eq!(events[0].stack, dropped);
    }

    #[test]
    fn full_stack_throw_records_the_entire_stack_as_one_prediction() {
        let (inventory, _, dropped) = predicted_drop_inventory(1);
        assert_eq!(dropped.item_id, 1);
        assert_eq!(dropped.count, 5);
        assert_eq!(inventory.player.pending_drops, vec![dropped]);
        assert_eq!(inventory.pending_drop_prediction_count(), 1);
        assert!(inventory.player.slots[36].is_empty());
    }

    #[test]
    fn unrelated_or_distant_item_entities_do_not_confirm_predicted_drops() {
        let (mut inventory, action_id, dropped) = predicted_drop_inventory(0);
        let wrong_item = ItemStack::new(43, 2, 64);
        inventory.observe_item_entity_stack(
            78,
            &wrong_item,
            [1.0, 64.0, 1.0],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );
        inventory.observe_item_entity_stack(
            79,
            &dropped,
            [20.0, 64.0, 0.0],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );

        assert_eq!(inventory.pending_drop_prediction_count(), 1);
        assert_eq!(inventory.player.pending_drops, vec![dropped]);
        assert!(inventory.take_drop_events().is_empty());

        inventory.expire_pending_actions(Instant::now() + Duration::from_secs(11));
        assert_eq!(inventory.pending_drop_prediction_count(), 0);
        assert!(inventory.player.pending_drops.is_empty());
        let events = inventory.take_drop_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, action_id);
        assert_eq!(events[0].entity_id, None);
        assert_eq!(events[0].resolution, PredictedDropResolution::Unobserved);
    }

    #[test]
    fn one_merged_item_entity_can_confirm_multiple_compatible_drop_predictions() {
        let before = player_inventory(1);
        let (mut first_prediction, first_packet) = before
            .predict_click(36, 0, SlotClickAction::Throw, false, &[])
            .unwrap();
        first_prediction
            .register_predicted_action(&before, &first_packet)
            .unwrap();
        let (mut predicted, second_packet) = first_prediction
            .predict_click(36, 0, SlotClickAction::Throw, false, &[])
            .unwrap();
        predicted
            .register_predicted_action(&first_prediction, &second_packet)
            .unwrap();

        let merged = ItemStack::new(1, 2, 64);
        predicted.observe_item_entity_stack(
            80,
            &merged,
            [0.5, 64.0, 0.5],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );

        assert_eq!(predicted.pending_drop_prediction_count(), 0);
        assert!(predicted.player.pending_drops.is_empty());
        let events = predicted.take_drop_events();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|event| {
            event.entity_id == Some(80) && event.resolution == PredictedDropResolution::Observed
        }));
    }

    #[test]
    fn smaller_later_drop_prediction_matches_before_larger_earlier_prediction() {
        let mut before = player_inventory(1);
        before.player.slots[37] = ItemStack::new(1, 1, 64);

        let (mut first_prediction, first_packet) = before
            .predict_click(36, 1, SlotClickAction::Throw, false, &[])
            .unwrap();
        let first_action = first_prediction
            .register_predicted_action(&before, &first_packet)
            .unwrap()
            .unwrap();
        let (mut predicted, second_packet) = first_prediction
            .predict_click(37, 1, SlotClickAction::Throw, false, &[])
            .unwrap();
        let second_action = predicted
            .register_predicted_action(&first_prediction, &second_packet)
            .unwrap()
            .unwrap();

        // A one-item entity cannot satisfy the earlier five-item prediction,
        // but it can satisfy the later one-item prediction.
        predicted.observe_item_entity_stack(
            81,
            &ItemStack::new(1, 1, 64),
            [0.5, 64.0, 0.5],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );
        assert_eq!(predicted.pending_drop_prediction_count(), 1);
        let events = predicted.take_drop_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, second_action);
        assert_eq!(events[0].stack.count, 1);
        assert_eq!(events[0].resolution, PredictedDropResolution::Observed);

        predicted.observe_item_entity_stack(
            82,
            &ItemStack::new(1, 5, 64),
            [0.5, 64.0, 0.5],
            [0.0, 64.0, 0.0],
            Instant::now(),
        );
        assert_eq!(predicted.pending_drop_prediction_count(), 0);
        let events = predicted.take_drop_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action_id, first_action);
        assert_eq!(events[0].stack.count, 5);
    }

    #[test]
    fn item_entity_destroy_emits_last_stack_and_forgets_entity() {
        let mut inventory = InventoryRuntime::default();
        let stack = ItemStack::new(1, 3, 64);
        inventory.track_item_entity_stack(77, &stack);

        assert_eq!(inventory.tracked_item_entity_count(), 1);
        inventory.observe_item_entity_removed(77);

        assert_eq!(inventory.tracked_item_entity_count(), 0);
        assert_eq!(
            inventory.take_item_entity_removed_events(),
            vec![ItemEntityRemovedEvent {
                entity_id: 77,
                stack,
                cause: ItemEntityRemovalCause::Undetermined,
            }]
        );
    }

    #[test]
    fn empty_item_entity_metadata_preserves_last_non_empty_lifecycle_stack() {
        let mut inventory = InventoryRuntime::default();
        let stack = ItemStack::new(1, 2, 64);
        inventory.track_item_entity_stack(78, &stack);
        inventory.track_item_entity_stack(78, &ItemStack::empty());

        inventory.observe_item_entity_removed(78);

        let events = inventory.take_item_entity_removed_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].entity_id, 78);
        assert_eq!(events[0].stack, stack);
        assert_eq!(events[0].cause, ItemEntityRemovalCause::Undetermined);
    }

    #[test]
    fn destroying_an_untracked_entity_does_not_emit_an_item_lifecycle_event() {
        let mut inventory = InventoryRuntime::default();
        inventory.observe_item_entity_removed(999);

        assert!(inventory.take_item_entity_removed_events().is_empty());
        assert_eq!(inventory.tracked_item_entity_count(), 0);
    }

    #[test]
    fn lectern_menu_has_one_takeable_non_insertable_book_slot() {
        let inventory = open_lectern_window();
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:lectern")
        );
        assert_eq!(window.container.slots.len(), 1);
        assert!(!window.container.rules[0].can_insert);
        assert!(window.container.rules[0].can_take);
        assert_eq!(window.container.rules[0].max_count, 1);
        assert_eq!(
            inventory.quick_move_targets(0).unwrap(),
            Vec::<usize>::new()
        );
        assert!(matches!(
            inventory.quick_move_targets(1),
            Err(super::InventoryRuntimeError::InvalidSlotIndex {
                slot: 1,
                slot_count: 1,
                ..
            })
        ));
    }

    #[test]
    fn lectern_quick_move_click_is_a_safe_noop_for_one_slot_window() {
        let mut inventory = open_lectern_window();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": 4,
                    "stateId": 2,
                    "slot": 0,
                    "item": wire_stack(1, 1)
                }),
            )
            .unwrap();

        let packet = inventory
            .click(0, 0, SlotClickAction::QuickMove, false, &[])
            .unwrap();

        assert!(packet.changed_slots.is_empty());
        assert_eq!(inventory.window(4).unwrap().container.slots[0].count, 1);
        assert!(inventory.cursor().is_empty());
    }

    #[test]
    fn lectern_page_property_is_server_synchronized_and_ignores_stale_windows() {
        let mut inventory = open_lectern_window();
        assert_eq!(
            inventory
                .apply_packet(
                    "craft_progress_bar",
                    &json!({ "windowId": 4, "property": 0, "value": 2 })
                )
                .unwrap(),
            super::InventoryUpdate::WindowPropertyChanged {
                window_id: 4,
                property: 0,
                value: 2
            }
        );
        assert_eq!(inventory.window(4).unwrap().properties.get(&0), Some(&2));

        assert_eq!(
            inventory
                .apply_packet(
                    "craft_progress_bar",
                    &json!({ "windowId": 3, "property": 0, "value": 7 })
                )
                .unwrap(),
            super::InventoryUpdate::Ignored
        );
        assert_eq!(inventory.window(4).unwrap().properties.get(&0), Some(&2));
    }

    #[test]
    fn revision_comparison_handles_java_int_wraparound() {
        assert!(!super::revision_is_stale(i32::MIN, i32::MAX));
        assert!(super::revision_is_stale(i32::MAX, i32::MIN));
        assert!(!super::revision_is_stale(7, 7));
    }
}

#[cfg(test)]
mod beacon_tests {
    use serde_json::json;

    use super::{InventoryRuntime, InventoryRuntimeError};
    use crate::player::inventory::ItemStack;

    fn open_beacon() -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 9,
                    "windowTitle": { "text": "Beacon" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 37],
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    #[test]
    fn beacon_payment_slot_is_single_item_and_fails_closed_until_tags_arrive() {
        let mut inventory = open_beacon();
        let window = inventory.window(4).unwrap();
        assert_eq!(
            window.inventory_type_key.as_deref(),
            Some("minecraft:beacon")
        );
        assert_eq!(window.container.slots.len(), 37);
        assert!(!window.container.rules[0].can_insert);
        assert!(window.container.rules[0].can_take);
        assert_eq!(window.container.rules[0].max_count, 1);

        inventory.set_beacon_slot_rules(Some(&[5, 6]));
        let window = inventory.window(4).unwrap();
        assert!(window.container.rules[0].can_insert);
        assert_eq!(window.container.rules[0].max_count, 1);
        assert!(window.container.rules[0].can_insert_stack(&ItemStack::new(5, 1, 64)));
        assert!(!window.container.rules[0].can_insert_stack(&ItemStack::new(7, 1, 64)));
    }

    #[test]
    fn beacon_quick_move_matches_payment_and_player_slot_ranges() {
        let mut inventory = open_beacon();
        inventory.set_beacon_slot_rules(Some(&[5, 6]));
        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::new(6, 1, 64);
            window.container.slots[1] = ItemStack::new(5, 1, 64);
            window.container.slots[28] = ItemStack::new(7, 1, 64);
        }

        assert_eq!(
            inventory
                .beacon_quick_move_targets(0, Some(&[5, 6]))
                .unwrap(),
            (1..37).rev().collect::<Vec<_>>()
        );
        assert_eq!(
            inventory
                .beacon_quick_move_targets(1, Some(&[5, 6]))
                .unwrap(),
            (28..37).collect::<Vec<_>>()
        );

        {
            let window = inventory.windows.get_mut(&4).unwrap();
            window.container.slots[0] = ItemStack::empty();
            window.container.slots[1] = ItemStack::new(5, 1, 64);
        }
        assert_eq!(
            inventory
                .beacon_quick_move_targets(1, Some(&[5, 6]))
                .unwrap(),
            vec![0]
        );
        assert_eq!(
            inventory
                .beacon_quick_move_targets(28, Some(&[5, 6]))
                .unwrap(),
            (1..28).collect::<Vec<_>>()
        );

        inventory.windows.get_mut(&4).unwrap().container.slots[1] = ItemStack::new(5, 2, 64);
        assert_eq!(
            inventory
                .beacon_quick_move_targets(1, Some(&[5, 6]))
                .unwrap(),
            (28..37).collect::<Vec<_>>()
        );
    }

    #[test]
    fn beacon_quick_move_requires_payment_tag_for_single_stack_and_validates_source() {
        let mut inventory = open_beacon();
        inventory.windows.get_mut(&4).unwrap().container.slots[1] = ItemStack::new(5, 1, 64);
        assert!(matches!(
            inventory.beacon_quick_move_targets(1, None),
            Err(InventoryRuntimeError::BeaconPaymentKnowledgeUnavailable)
        ));
        assert!(matches!(
            inventory.beacon_quick_move_targets(37, Some(&[5])),
            Err(InventoryRuntimeError::InvalidSlotIndex {
                slot: 37,
                slot_count: 37,
                ..
            })
        ));
    }
}
