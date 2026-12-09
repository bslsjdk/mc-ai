//! Inventory, item-stack and revisioned container click prediction.
//!
//! A container click is predicted locally first. The outbound Click Container
//! packet contains only changed slots, plus the predicted cursor stack and the
//! server-provided revision. Per-screen quick-move routes are supplied by the
//! concrete screen-handler adapter instead of being guessed here.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use serde_json::{Value, json};
use thiserror::Error;

// The pinned 1.21.1 item table contains 1,333 vanilla item definitions.
// Parse it once, then keep the inventory hot path to one average-O(1) lookup
// per decoded stack instead of scanning the JSON array for every slot packet.
static ITEM_MAX_STACK_SIZES: OnceLock<HashMap<i32, i32>> = OnceLock::new();
static ITEM_IDS_BY_NAME: OnceLock<HashMap<String, i32>> = OnceLock::new();

/// Resolve a Vanilla 1.21.1 item registry ID from its namespaced path.
pub fn vanilla_item_id(name: &str) -> Option<i32> {
    let item_ids = ITEM_IDS_BY_NAME.get_or_init(|| {
        let items: Value =
            serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/items.json"))
                .expect("checked-in Minecraft 1.21.1 item catalog must be valid JSON");
        items
            .as_array()
            .expect("Minecraft 1.21.1 item catalog must be an array")
            .iter()
            .filter_map(|item| {
                let name = item.get("name").and_then(Value::as_str)?.to_owned();
                let id = item
                    .get("id")
                    .and_then(Value::as_i64)
                    .and_then(|value| i32::try_from(value).ok())?;
                Some((name, id))
            })
            .collect()
    });
    item_ids.get(name).copied()
}

fn vanilla_item_max_stack_catalog() -> &'static HashMap<i32, i32> {
    ITEM_MAX_STACK_SIZES.get_or_init(|| {
        let items: Value =
            serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/items.json"))
                .expect("checked-in Minecraft 1.21.1 item catalog must be valid JSON");
        items
            .as_array()
            .expect("Minecraft 1.21.1 item catalog must be an array")
            .iter()
            .filter_map(|item| {
                let id = item
                    .get("id")
                    .and_then(Value::as_i64)
                    .and_then(|value| i32::try_from(value).ok())?;
                let max_count = item
                    .get("stackSize")
                    .and_then(Value::as_i64)
                    .and_then(|value| i32::try_from(value).ok())?;
                (1..=99).contains(&max_count).then_some((id, max_count))
            })
            .collect()
    })
}

/// Whether an item ID belongs to the pinned Vanilla 1.21.1 item catalogue.
/// This distinguishes known Vanilla items without a remainder from modded
/// items whose remainder behavior is not represented by the local catalogue.
pub(crate) fn is_vanilla_item_id(item_id: i32) -> bool {
    vanilla_item_max_stack_catalog().contains_key(&item_id)
}

pub(crate) fn vanilla_item_max_stack_size(item_id: i32) -> i32 {
    // Unknown IDs are possible on modded servers. Until negotiated registries
    // are wired into inventory decoding, retain the vanilla common default.
    vanilla_item_max_stack_catalog()
        .get(&item_id)
        .copied()
        .unwrap_or(64)
}

/// Vanilla 1.21.1 items whose registered default components include MAX_DAMAGE
/// and DAMAGE. This is deliberately separate from max stack size: many
/// non-damageable items also have a stack limit of one.
const VANILLA_DAMAGEABLE_ITEM_NAMES: [&str; 68] = [
    "wooden_sword",
    "wooden_shovel",
    "wooden_pickaxe",
    "wooden_axe",
    "wooden_hoe",
    "stone_sword",
    "stone_shovel",
    "stone_pickaxe",
    "stone_axe",
    "stone_hoe",
    "golden_sword",
    "golden_shovel",
    "golden_pickaxe",
    "golden_axe",
    "golden_hoe",
    "iron_sword",
    "iron_shovel",
    "iron_pickaxe",
    "iron_axe",
    "iron_hoe",
    "diamond_sword",
    "diamond_shovel",
    "diamond_pickaxe",
    "diamond_axe",
    "diamond_hoe",
    "netherite_sword",
    "netherite_shovel",
    "netherite_pickaxe",
    "netherite_axe",
    "netherite_hoe",
    "leather_helmet",
    "leather_chestplate",
    "leather_leggings",
    "leather_boots",
    "chainmail_helmet",
    "chainmail_chestplate",
    "chainmail_leggings",
    "chainmail_boots",
    "iron_helmet",
    "iron_chestplate",
    "iron_leggings",
    "iron_boots",
    "diamond_helmet",
    "diamond_chestplate",
    "diamond_leggings",
    "diamond_boots",
    "golden_helmet",
    "golden_chestplate",
    "golden_leggings",
    "golden_boots",
    "netherite_helmet",
    "netherite_chestplate",
    "netherite_leggings",
    "netherite_boots",
    "turtle_helmet",
    "wolf_armor",
    "carrot_on_a_stick",
    "warped_fungus_on_a_stick",
    "elytra",
    "flint_and_steel",
    "bow",
    "fishing_rod",
    "shears",
    "mace",
    "shield",
    "trident",
    "crossbow",
    "brush",
];

fn vanilla_damageable_item_ids() -> &'static HashSet<i32> {
    static ITEM_IDS: OnceLock<HashSet<i32>> = OnceLock::new();
    ITEM_IDS.get_or_init(|| {
        let ids: HashSet<i32> = VANILLA_DAMAGEABLE_ITEM_NAMES
            .iter()
            .map(|name| {
                vanilla_item_id(name)
                    .unwrap_or_else(|| panic!("missing Vanilla 1.21.1 damageable item {name}"))
            })
            .collect();
        assert_eq!(
            ids.len(),
            VANILLA_DAMAGEABLE_ITEM_NAMES.len(),
            "Vanilla damageable item catalog must contain 68 unique IDs"
        );
        ids
    })
}

fn enchantment_component_has_entries(value: &Value) -> bool {
    match value {
        Value::Array(entries) => !entries.is_empty(),
        Value::Object(fields) => {
            if let Some(levels) = fields.get("levels") {
                return match levels {
                    Value::Array(entries) => !entries.is_empty(),
                    Value::Object(entries) => !entries.is_empty(),
                    _ => false,
                };
            }
            if let Some(enchantments) = fields.get("enchantments") {
                return enchantment_component_has_entries(enchantments);
            }
            fields.keys().any(|key| key != "show_in_tooltip")
        }
        _ => false,
    }
}

fn max_stack_size_component(value: &Value) -> Option<i32> {
    let raw = value
        .as_i64()
        .or_else(|| value.get("value").and_then(Value::as_i64))?;
    let max_count = i32::try_from(raw).ok()?;
    (1..=99).contains(&max_count).then_some(max_count)
}

/// Item stack including the 1.20.5+ added/removed component delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: i32,
    pub max_count: i32,
    pub added_components: BTreeMap<String, Value>,
    pub removed_components: BTreeSet<String>,
}

impl Default for ItemStack {
    fn default() -> Self {
        Self::empty()
    }
}

impl ItemStack {
    pub const fn empty() -> Self {
        Self {
            item_id: 0,
            count: 0,
            max_count: 64,
            added_components: BTreeMap::new(),
            removed_components: BTreeSet::new(),
        }
    }

    /// Decode the `Slot` value produced by the compiled 1.21.1 protocol schema.
    ///
    /// Unknown data components are preserved as JSON so newer or modded item
    /// components do not make the inventory model lossy.
    pub fn from_wire(value: &Value) -> Result<Self, InventoryError> {
        let count = value
            .get("itemCount")
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or(InventoryError::InvalidStackField("itemCount"))?;
        if count <= 0 {
            return Ok(Self::empty());
        }

        let item_id = value
            .get("itemId")
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or(InventoryError::InvalidStackField("itemId"))?;

        let mut stack = Self::new(item_id, count, vanilla_item_max_stack_size(item_id));
        if let Some(components) = value.get("components").and_then(Value::as_array) {
            for component in components {
                let name = component
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or(InventoryError::InvalidStackField("components.type"))?;
                let data = component.get("data").cloned().unwrap_or(Value::Null);
                if name == "minecraft:max_stack_size" || name == "max_stack_size" {
                    stack.max_count = max_stack_size_component(&data).ok_or(
                        InventoryError::InvalidStackField("components.max_stack_size"),
                    )?;
                }
                stack.added_components.insert(name.to_owned(), data);
            }
        }
        if let Some(components) = value.get("removeComponents").and_then(Value::as_array) {
            for component in components {
                let name = component
                    .get("type")
                    .and_then(Value::as_str)
                    .ok_or(InventoryError::InvalidStackField("removeComponents.type"))?;
                stack.removed_components.insert(name.to_owned());
            }
        }

        Ok(stack)
    }

    pub fn new(item_id: i32, count: i32, max_count: i32) -> Self {
        if count <= 0 {
            return Self::empty();
        }
        Self {
            item_id,
            count,
            max_count: max_count.max(1),
            added_components: BTreeMap::new(),
            removed_components: BTreeSet::new(),
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.count <= 0
    }

    fn has_component(&self, component: &str, default_present: bool) -> bool {
        let short_name = component.strip_prefix("minecraft:").unwrap_or(component);
        if self.added_components.contains_key(component)
            || self.added_components.contains_key(short_name)
        {
            return true;
        }
        if self.removed_components.contains(component)
            || self.removed_components.contains(short_name)
        {
            return false;
        }
        default_present
    }

    /// Mirrors 1.21.1 ItemStack.isDamageable(): both MAX_DAMAGE and DAMAGE
    /// components must exist, and UNBREAKABLE must be absent. Vanilla defaults
    /// are supplied by the pinned item registry; stack deltas override them.
    pub fn is_damageable(&self) -> bool {
        if self.is_empty() {
            return false;
        }
        let vanilla_default = vanilla_damageable_item_ids().contains(&self.item_id);
        self.has_component("minecraft:max_damage", vanilla_default)
            && self.has_component("minecraft:damage", vanilla_default)
            && !self.has_component("minecraft:unbreakable", false)
    }

    /// Mirrors EnchantmentHelper.hasEnchantments for normal and stored
    /// enchantment components. Empty component payloads do not qualify.
    pub fn has_enchantments(&self) -> bool {
        if self.is_empty() {
            return false;
        }
        ["minecraft:enchantments", "minecraft:stored_enchantments"]
            .iter()
            .any(|name| {
                self.added_components
                    .get(*name)
                    .or_else(|| {
                        self.added_components
                            .get(name.strip_prefix("minecraft:").unwrap_or(name))
                    })
                    .is_some_and(enchantment_component_has_entries)
            })
    }

    pub fn is_damageable_or_enchanted(&self) -> bool {
        self.is_damageable() || self.has_enchantments()
    }

    pub fn same_item_and_components(&self, other: &Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.item_id == other.item_id
            && self.added_components == other.added_components
            && self.removed_components == other.removed_components
    }

    pub fn wire_value(&self) -> Value {
        if self.is_empty() {
            return json!({ "itemCount": 0 });
        }
        let components: Vec<Value> = self
            .added_components
            .iter()
            .map(|(name, value)| json!({ "type": name, "data": value }))
            .collect();
        let remove_components: Vec<Value> = self
            .removed_components
            .iter()
            .map(|name| json!({ "type": name }))
            .collect();
        json!({
            "itemCount": self.count,
            "itemId": self.item_id,
            "addedComponentCount": components.len(),
            "removedComponentCount": remove_components.len(),
            "components": components,
            "removeComponents": remove_components
        })
    }

    fn split_off(&mut self, amount: i32) -> Self {
        let taken = amount.clamp(0, self.count);
        if taken == 0 {
            return Self::empty();
        }
        self.count -= taken;
        let mut output = self.clone();
        output.count = taken;
        if self.count == 0 {
            *self = Self::empty();
        }
        output
    }

    fn room(&self, slot_max: i32) -> i32 {
        if self.is_empty() {
            slot_max.max(0)
        } else {
            (slot_max.min(self.max_count) - self.count).max(0)
        }
    }
}

/// Data-driven item property checks used by special vanilla slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotInsertPredicate {
    DamageableOrEnchanted,
}

/// Per-slot policy supplied by the concrete vanilla screen-handler adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotRule {
    pub can_take: bool,
    pub can_insert: bool,
    pub max_count: i32,
    /// Optional per-item limit used by special slots such as FurnaceFuelSlot.
    pub max_count_by_item: Option<(i32, i32)>,
    /// Optional item allowlist for slots whose canInsert predicate is dynamic.
    pub allowed_item_ids: Option<Arc<HashSet<i32>>>,
    /// Optional item denylist for slots that reject a known set of item types.
    pub blocked_item_ids: Option<Arc<HashSet<i32>>>,
    /// Optional component-aware predicate for slots such as GrindstoneInputSlot.
    pub insert_predicate: Option<SlotInsertPredicate>,
}

impl SlotRule {
    pub fn can_insert_stack(&self, stack: &ItemStack) -> bool {
        self.can_insert
            && self
                .allowed_item_ids
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&stack.item_id))
            && self
                .blocked_item_ids
                .as_ref()
                .is_none_or(|blocked| !blocked.contains(&stack.item_id))
            && self
                .insert_predicate
                .is_none_or(|predicate| match predicate {
                    SlotInsertPredicate::DamageableOrEnchanted => {
                        stack.is_damageable_or_enchanted()
                    }
                })
    }

    pub fn max_count_for(&self, stack: &ItemStack) -> i32 {
        let limit = self
            .max_count_by_item
            .filter(|(item_id, _)| *item_id == stack.item_id)
            .map_or(self.max_count, |(_, max_count)| {
                self.max_count.min(max_count)
            });
        limit.min(stack.max_count).max(0)
    }
}

impl Default for SlotRule {
    fn default() -> Self {
        Self {
            can_take: true,
            can_insert: true,
            max_count: 64,
            max_count_by_item: None,
            allowed_item_ids: None,
            blocked_item_ids: None,
            insert_predicate: None,
        }
    }
}

/// Slot click action IDs follow vanilla SlotActionType enum declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum SlotClickAction {
    Pickup = 0,
    QuickMove = 1,
    Swap = 2,
    Clone = 3,
    Throw = 4,
    QuickCraft = 5,
    PickupAll = 6,
}

impl SlotClickAction {
    pub const fn id(self) -> i32 {
        self as i32
    }
}

/// A changed slot in Click Container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedSlot {
    pub slot: i16,
    pub stack: ItemStack,
}

/// Exact predicted payload required by 1.21.1 Click Container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickPacket {
    pub sync_id: u8,
    pub revision: i32,
    pub slot: i16,
    pub button: i8,
    pub action: SlotClickAction,
    pub changed_slots: Vec<ChangedSlot>,
    pub cursor: ItemStack,
}

impl ClickPacket {
    pub const fn packet_name(&self) -> &'static str {
        "window_click"
    }

    pub fn payload(&self) -> Value {
        let changed_slots: Vec<Value> = self
            .changed_slots
            .iter()
            .map(|entry| {
                json!({
                    "location": entry.slot,
                    "item": entry.stack.wire_value()
                })
            })
            .collect();
        json!({
            "windowId": self.sync_id,
            "stateId": self.revision,
            "slot": self.slot,
            "mouseButton": self.button,
            "mode": self.action.id(),
            "changedSlots": changed_slots,
            "cursorItem": self.cursor.wire_value()
        })
    }
}

/// Client-side quick-craft drag session (stage 0 -> 1* -> 2).
#[derive(Debug, Clone, Default)]
struct QuickCraftState {
    mode: Option<u8>,
    slots: BTreeSet<usize>,
}

/// Predicted state for one open screen handler.
#[derive(Debug, Clone)]
pub struct ContainerState {
    pub sync_id: u8,
    pub revision: i32,
    pub slots: Vec<ItemStack>,
    pub rules: Vec<SlotRule>,
    pub cursor: ItemStack,
    /// Items the vanilla client would drop when an inventory swap cannot fit
    /// the displaced stack anywhere in the player inventory.
    pub pending_drops: Vec<ItemStack>,
    quick_craft: QuickCraftState,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum InventoryError {
    #[error("slot index {slot} is outside the container size {length}")]
    SlotOutOfRange { slot: usize, length: usize },
    #[error("changed slot count {actual} exceeds packet limit {limit}")]
    TooManyChangedSlots { actual: usize, limit: usize },
    #[error("container player inventory does not contain hotbar/offhand slot {slot}")]
    PlayerSlotOutOfRange { slot: usize },
    #[error("decoded item stack is missing or has an invalid field: {0}")]
    InvalidStackField(&'static str),
}

impl ContainerState {
    pub fn new(sync_id: u8, revision: i32, slot_count: usize) -> Self {
        Self {
            sync_id,
            revision,
            slots: vec![ItemStack::empty(); slot_count],
            rules: vec![SlotRule::default(); slot_count],
            cursor: ItemStack::empty(),
            pending_drops: Vec::new(),
            quick_craft: QuickCraftState::default(),
        }
    }

    pub fn apply_full_sync(&mut self, revision: i32, stacks: Vec<ItemStack>, cursor: ItemStack) {
        self.revision = revision;
        self.slots = stacks;
        self.rules.resize(self.slots.len(), SlotRule::default());
        self.cursor = cursor;
        self.quick_craft = QuickCraftState::default();
    }

    pub fn apply_server_slot(&mut self, revision: i32, slot: i16, stack: ItemStack) {
        self.revision = revision;
        if slot == -1 {
            self.cursor = stack;
        } else if let Ok(index) = usize::try_from(slot)
            && let Some(target) = self.slots.get_mut(index)
        {
            *target = stack;
        }
    }

    pub fn close(&mut self) {
        self.cursor = ItemStack::empty();
        self.quick_craft = QuickCraftState::default();
    }

    /// Apply a click prediction and construct its changed-slot packet.
    ///
    /// quick_move_targets is the exact destination ordering defined by the
    /// active vanilla ScreenHandler subclass. For all other click kinds it is
    /// ignored. player_inventory uses vanilla PlayerInventory indices:
    /// hotbar 0..8 and offhand 40.
    pub fn click(
        &mut self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        player_inventory: &mut [ItemStack],
        quick_move_targets: &[usize],
    ) -> Result<ClickPacket, InventoryError> {
        let before = self.slots.clone();
        self.apply_click(
            slot,
            button,
            action,
            creative,
            player_inventory,
            quick_move_targets,
        )?;

        let mut changed_slots = Vec::new();
        for (index, (old, new)) in before.iter().zip(&self.slots).enumerate() {
            if old != new {
                changed_slots.push(ChangedSlot {
                    slot: index as i16,
                    stack: new.clone(),
                });
            }
        }
        if changed_slots.len() > 128 {
            return Err(InventoryError::TooManyChangedSlots {
                actual: changed_slots.len(),
                limit: 128,
            });
        }

        Ok(ClickPacket {
            sync_id: self.sync_id,
            revision: self.revision,
            slot,
            button,
            action,
            changed_slots,
            cursor: self.cursor.clone(),
        })
    }

    fn apply_click(
        &mut self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        player_inventory: &mut [ItemStack],
        quick_move_targets: &[usize],
    ) -> Result<(), InventoryError> {
        if action == SlotClickAction::QuickCraft {
            return self.quick_craft(slot, button, creative);
        }
        self.quick_craft = QuickCraftState::default();

        match action {
            SlotClickAction::Pickup => self.pickup(slot, button),
            SlotClickAction::QuickMove => self.quick_move(slot, quick_move_targets),
            SlotClickAction::Swap => self.swap(slot, button, player_inventory),
            SlotClickAction::Clone => self.clone_stack(slot, creative),
            SlotClickAction::Throw => self.throw_stack(slot, button),
            SlotClickAction::PickupAll => self.pickup_all(slot, button),
            SlotClickAction::QuickCraft => unreachable!(),
        }
    }

    fn pickup(&mut self, slot: i16, button: i8) -> Result<(), InventoryError> {
        if button != 0 && button != 1 {
            return Ok(());
        }
        if slot == -999 {
            if !self.cursor.is_empty() {
                let amount = if button == 0 { self.cursor.count } else { 1 };
                self.cursor.split_off(amount);
            }
            return Ok(());
        }
        let index = self.checked_slot(slot)?;
        let rule = self.rules[index].clone();
        let target = &mut self.slots[index];
        let left = button == 0;

        if target.is_empty() {
            if !self.cursor.is_empty() && rule.can_insert_stack(&self.cursor) {
                let amount = if left { self.cursor.count } else { 1 };
                let amount = amount.min(rule.max_count_for(&self.cursor));
                if amount > 0 {
                    let placed = self.cursor.split_off(amount);
                    *target = placed;
                }
            }
        } else if self.cursor.is_empty() {
            if rule.can_take {
                let amount = if left {
                    target.count
                } else {
                    (target.count + 1) / 2
                };
                self.cursor = target.split_off(amount);
            }
        } else if rule.can_insert_stack(&self.cursor) {
            if target.same_item_and_components(&self.cursor) {
                let amount = if left { self.cursor.count } else { 1 };
                let amount = amount.min(target.room(rule.max_count_for(target)));
                if amount > 0 {
                    let moved = self.cursor.split_off(amount);
                    target.count += moved.count;
                }
            } else if rule.can_take && self.cursor.count <= rule.max_count_for(&self.cursor) {
                std::mem::swap(target, &mut self.cursor);
            }
        } else if target.same_item_and_components(&self.cursor) && rule.can_take {
            let amount = if left {
                target.count
            } else {
                (target.count + 1) / 2
            };
            let amount = amount.min(self.cursor.room(self.cursor.max_count));
            if amount > 0 {
                let moved = target.split_off(amount);
                self.cursor.count += moved.count;
            }
        }
        Ok(())
    }

    fn quick_move(&mut self, slot: i16, targets: &[usize]) -> Result<(), InventoryError> {
        let source = self.checked_slot(slot)?;
        if !self.rules[source].can_take || self.slots[source].is_empty() {
            return Ok(());
        }
        let mut moving = self.slots[source].clone();
        let slots_len = self.slots.len();

        // Validate the complete adapter-supplied route before mutating any slot.
        // This keeps malformed routes transactional instead of leaving a
        // partially transferred stack behind when a later index is invalid.
        for &destination in targets {
            if destination >= slots_len || destination >= self.rules.len() {
                return Err(InventoryError::SlotOutOfRange {
                    slot: destination,
                    length: slots_len,
                });
            }
        }

        // Vanilla ScreenHandler.insertItem performs one ordered merge pass
        // over existing compatible stacks before considering empty slots.
        for &destination in targets {
            if destination == source {
                continue;
            }
            let target = &mut self.slots[destination];
            let rule = self.rules[destination].clone();
            if target.is_empty() || !target.same_item_and_components(&moving) {
                continue;
            }

            let amount = target.room(rule.max_count_for(target)).min(moving.count);
            if amount > 0 {
                let inserted = moving.split_off(amount);
                target.count += inserted.count;
            }
            if moving.is_empty() {
                break;
            }
        }

        // Vanilla then walks every destination in order, filling each
        // eligible empty slot until the source stack is exhausted.
        if !moving.is_empty() {
            for &destination in targets {
                if destination == source {
                    continue;
                }
                let target = &mut self.slots[destination];
                let rule = self.rules[destination].clone();
                if target.is_empty() && rule.can_insert_stack(&moving) {
                    let slot_limit = rule.max_count_for(&moving);
                    let amount = moving.count.min(slot_limit);
                    if amount > 0 {
                        *target = moving.split_off(amount);
                    }
                }
                if moving.is_empty() {
                    break;
                }
            }
        }

        self.slots[source] = moving;
        Ok(())
    }

    fn swap(
        &mut self,
        slot: i16,
        button: i8,
        player_inventory: &mut [ItemStack],
    ) -> Result<(), InventoryError> {
        let Some(player_slot) = (if (0..9).contains(&button) || button == 40 {
            usize::try_from(button).ok()
        } else {
            None
        }) else {
            return Ok(());
        };
        if player_slot >= player_inventory.len() {
            return Err(InventoryError::PlayerSlotOutOfRange { slot: player_slot });
        }
        let index = self.checked_slot(slot)?;
        let rule = self.rules[index].clone();

        // Keep the container slot and player inventory borrows scoped. In the
        // oversized-stack path, vanilla puts the displaced container stack
        // back into inventory and drops any remainder instead of losing it.
        let displaced = {
            let player_stack = &mut player_inventory[player_slot];
            let target = &mut self.slots[index];

            if player_stack.is_empty() && !target.is_empty() {
                if rule.can_take {
                    *player_stack = std::mem::take(target);
                }
                None
            } else if target.is_empty() && !player_stack.is_empty() {
                if rule.can_insert_stack(player_stack) {
                    let amount = player_stack.count.min(rule.max_count_for(player_stack));
                    *target = player_stack.split_off(amount);
                }
                None
            } else if !player_stack.is_empty()
                && !target.is_empty()
                && rule.can_take
                && rule.can_insert_stack(player_stack)
            {
                if player_stack.count > rule.max_count_for(player_stack) {
                    let moved = player_stack.split_off(rule.max_count_for(player_stack));
                    Some(std::mem::replace(target, moved))
                } else {
                    std::mem::swap(player_stack, target);
                    None
                }
            } else {
                None
            }
        };

        if let Some(mut stack) = displaced {
            // PlayerInventory.insertStack merges before consuming an empty slot.
            for inventory_stack in player_inventory.iter_mut() {
                if stack.is_empty() {
                    break;
                }
                if inventory_stack.same_item_and_components(&stack) {
                    let room = inventory_stack.room(inventory_stack.max_count);
                    let amount = room.min(stack.count);
                    if amount > 0 {
                        inventory_stack.count += stack.split_off(amount).count;
                    }
                }
            }
            if !stack.is_empty() {
                if let Some(empty) = player_inventory.iter_mut().find(|entry| entry.is_empty()) {
                    *empty = stack;
                } else {
                    self.pending_drops.push(stack);
                }
            }
        }
        Ok(())
    }

    fn clone_stack(&mut self, slot: i16, creative: bool) -> Result<(), InventoryError> {
        if !creative || !self.cursor.is_empty() {
            return Ok(());
        }
        let index = self.checked_slot(slot)?;
        if !self.slots[index].is_empty() {
            self.cursor = self.slots[index].clone();
            self.cursor.count = self.cursor.max_count;
        }
        Ok(())
    }

    fn throw_stack(&mut self, slot: i16, button: i8) -> Result<(), InventoryError> {
        if !self.cursor.is_empty() || slot < 0 {
            return Ok(());
        }
        let index = self.checked_slot(slot)?;
        if !self.rules[index].can_take {
            return Ok(());
        }
        let amount = if button == 0 {
            1
        } else {
            self.slots[index].count
        };
        self.slots[index].split_off(amount);
        Ok(())
    }

    fn pickup_all(&mut self, slot: i16, button: i8) -> Result<(), InventoryError> {
        if slot < 0 || self.cursor.is_empty() || (button != 0 && button != 1) {
            return Ok(());
        }
        let clicked = self.checked_slot(slot)?;
        if !self.slots[clicked].is_empty() && self.rules[clicked].can_take {
            return Ok(());
        }

        // Vanilla searches partial stacks before full stacks. Traverse by
        // index instead of materializing a Vec, keeping the two O(n) passes
        // allocation-free (O(1) auxiliary memory).
        let slot_count = self.slots.len();
        for partial_only in [true, false] {
            for offset in 0..slot_count {
                if self.cursor.count >= self.cursor.max_count {
                    return Ok(());
                }
                let index = if button == 0 {
                    offset
                } else {
                    slot_count - 1 - offset
                };
                if !self.rules[index].can_take {
                    continue;
                }
                let source = &mut self.slots[index];
                if source.is_empty() || !source.same_item_and_components(&self.cursor) {
                    continue;
                }
                if partial_only && source.count >= source.max_count {
                    continue;
                }
                let amount = source.count.min(self.cursor.max_count - self.cursor.count);
                let removed = source.split_off(amount);
                self.cursor.count += removed.count;
            }
        }
        Ok(())
    }

    fn quick_craft(&mut self, slot: i16, button: i8, creative: bool) -> Result<(), InventoryError> {
        // Protocol 767 packs the stage in the low two bits and the
        // mouse mode in the high two bits (stage | mode << 2).
        let stage = (button as u8) & 3;
        let mode = ((button as u8) >> 2) & 3;
        match stage {
            0 => {
                self.quick_craft = QuickCraftState::default();
                if self.cursor.is_empty() || mode > 2 || (mode == 2 && !creative) {
                    return Ok(());
                }
                self.quick_craft.mode = Some(mode);
            }
            1 => {
                let Some(active_mode) = self.quick_craft.mode else {
                    return Ok(());
                };
                let index = self.checked_slot(slot)?;
                let rule = self.rules[index].clone();
                let target = &self.slots[index];
                if !rule.can_insert_stack(&self.cursor)
                    || (!target.is_empty() && !target.same_item_and_components(&self.cursor))
                {
                    return Ok(());
                }
                if active_mode != 2 && self.cursor.count <= self.quick_craft.slots.len() as i32 {
                    return Ok(());
                }
                self.quick_craft.slots.insert(index);
            }
            2 => {
                let Some(active_mode) = self.quick_craft.mode.take() else {
                    self.quick_craft.slots.clear();
                    return Ok(());
                };
                let indices: Vec<usize> = self.quick_craft.slots.iter().copied().collect();
                let total = self.cursor.count;
                let slots_count = indices.len() as i32;
                if slots_count == 0 {
                    return Ok(());
                }
                for index in indices {
                    let rule = self.rules[index].clone();
                    let target = &mut self.slots[index];
                    let existing = target.count;
                    let desired = match active_mode {
                        0 => total / slots_count,
                        1 => 1,
                        2 => self.cursor.max_count,
                        _ => 0,
                    };
                    let target_max = rule.max_count_for(&self.cursor);
                    let add = (desired + existing).min(target_max) - existing;
                    if add <= 0 {
                        continue;
                    }
                    if target.is_empty() {
                        *target = self.cursor.clone();
                        target.count = add;
                    } else {
                        target.count += add;
                    }
                    if active_mode != 2 {
                        self.cursor.count -= add;
                    }
                }
                if self.cursor.count <= 0 {
                    self.cursor = ItemStack::empty();
                }
                self.quick_craft.slots.clear();
            }
            _ => {
                self.quick_craft = QuickCraftState::default();
            }
        }
        Ok(())
    }

    fn checked_slot(&self, slot: i16) -> Result<usize, InventoryError> {
        let index = usize::try_from(slot).map_err(|_| InventoryError::SlotOutOfRange {
            slot: usize::MAX,
            length: self.slots.len(),
        })?;
        if index >= self.slots.len() {
            return Err(InventoryError::SlotOutOfRange {
                slot: index,
                length: self.slots.len(),
            });
        }
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::{ContainerState, ItemStack, SlotClickAction, SlotRule};

    fn stack(item_id: i32, count: i32) -> ItemStack {
        ItemStack::new(item_id, count, 64)
    }

    #[test]
    fn vanilla_damageability_is_not_inferred_from_stack_size() {
        for name in [
            "wooden_sword",
            "diamond_sword",
            "netherite_pickaxe",
            "elytra",
            "wolf_armor",
            "mace",
        ] {
            let item_id = super::vanilla_item_id(name).unwrap();
            let decoded = ItemStack::from_wire(&serde_json::json!({
                "itemCount": 1,
                "itemId": item_id
            }))
            .unwrap();
            assert!(decoded.is_damageable(), "{name} must be damageable");
        }

        for name in ["stone", "saddle", "diamond_horse_armor", "music_disc_13"] {
            let item_id = super::vanilla_item_id(name).unwrap();
            let decoded = ItemStack::from_wire(&serde_json::json!({
                "itemCount": 1,
                "itemId": item_id
            }))
            .unwrap();
            assert!(!decoded.is_damageable(), "{name} must not be damageable");
        }
    }

    #[test]
    fn damageability_respects_component_overrides_removals_and_unbreakable() {
        let sword_id = super::vanilla_item_id("diamond_sword").unwrap();
        let stone_id = super::vanilla_item_id("stone").unwrap();

        let removed_max_damage = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": sword_id,
            "removeComponents": [{ "type": "minecraft:max_damage" }]
        }))
        .unwrap();
        assert!(!removed_max_damage.is_damageable());

        let unbreakable = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": sword_id,
            "components": [{ "type": "minecraft:unbreakable", "data": {} }]
        }))
        .unwrap();
        assert!(!unbreakable.is_damageable());

        let custom_damageable = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": stone_id,
            "components": [
                { "type": "minecraft:max_damage", "data": 100 },
                { "type": "minecraft:damage", "data": 0 }
            ]
        }))
        .unwrap();
        assert!(custom_damageable.is_damageable());
    }

    #[test]
    fn enchantment_detection_handles_normal_stored_and_empty_components() {
        let book_id = super::vanilla_item_id("enchanted_book").unwrap();
        let normal = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": super::vanilla_item_id("diamond_sword").unwrap(),
            "components": [{
                "type": "minecraft:enchantments",
                "data": { "levels": { "minecraft:sharpness": 3 }, "show_in_tooltip": true }
            }]
        }))
        .unwrap();
        let stored = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": book_id,
            "components": [{
                "type": "minecraft:stored_enchantments",
                "data": { "levels": { "minecraft:efficiency": 2 }, "show_in_tooltip": true }
            }]
        }))
        .unwrap();
        let empty = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": book_id,
            "components": [{
                "type": "minecraft:stored_enchantments",
                "data": { "levels": {}, "show_in_tooltip": true }
            }]
        }))
        .unwrap();

        let zero_level_entry = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": book_id,
            "components": [{
                "type": "minecraft:stored_enchantments",
                "data": { "levels": { "minecraft:sharpness": 0 }, "show_in_tooltip": true }
            }]
        }))
        .unwrap();

        assert!(normal.has_enchantments());
        assert!(stored.has_enchantments());
        assert!(!empty.has_enchantments());
        // ItemEnchantmentsComponent.isEmpty checks map cardinality, not levels.
        assert!(zero_level_entry.has_enchantments());
        assert!(stored.is_damageable_or_enchanted());
    }

    #[test]
    fn grindstone_insert_predicate_accepts_only_damageable_or_enchanted_stacks() {
        let rule = SlotRule {
            insert_predicate: Some(super::SlotInsertPredicate::DamageableOrEnchanted),
            ..SlotRule::default()
        };
        let sword = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": super::vanilla_item_id("diamond_sword").unwrap()
        }))
        .unwrap();
        let book = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": super::vanilla_item_id("enchanted_book").unwrap(),
            "components": [{
                "type": "minecraft:stored_enchantments",
                "data": { "levels": { "minecraft:sharpness": 1 } }
            }]
        }))
        .unwrap();
        let stone = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": super::vanilla_item_id("stone").unwrap()
        }))
        .unwrap();

        assert!(rule.can_insert_stack(&sword));
        assert!(rule.can_insert_stack(&book));
        assert!(!rule.can_insert_stack(&stone));
    }

    #[test]
    fn decoded_stacks_use_the_pinned_vanilla_item_catalog() {
        for (item_id, expected_max_count) in [
            (1, 64),   // stone
            (908, 16), // bucket
            (909, 1),  // water bucket
            (993, 16), // ender pearl
            (838, 1),  // diamond sword
        ] {
            let decoded = ItemStack::from_wire(&serde_json::json!({
                "itemCount": 1,
                "itemId": item_id
            }))
            .unwrap();
            assert_eq!(decoded.max_count, expected_max_count, "item id {item_id}");
        }
    }

    #[test]
    fn max_stack_size_data_component_overrides_catalog_default() {
        let decoded = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 8,
            "itemId": 1,
            "components": [{
                "type": "minecraft:max_stack_size",
                "data": 8
            }]
        }))
        .unwrap();
        assert_eq!(decoded.max_count, 8);
        assert_eq!(decoded.added_components["minecraft:max_stack_size"], 8);
    }

    #[test]
    fn malformed_max_stack_size_component_is_rejected() {
        let result = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 1,
            "itemId": 1,
            "components": [{
                "type": "minecraft:max_stack_size",
                "data": 0
            }]
        }));
        assert_eq!(
            result.unwrap_err(),
            super::InventoryError::InvalidStackField("components.max_stack_size")
        );
    }

    #[test]
    fn left_pickup_moves_entire_stack_to_cursor_and_reports_changed_slot() {
        let mut container = ContainerState::new(2, 17, 5);
        container.slots[1] = stack(12, 16);
        let packet = container
            .click(1, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();
        assert!(container.slots[1].is_empty());
        assert_eq!(container.cursor.count, 16);
        assert_eq!(packet.sync_id, 2);
        assert_eq!(packet.revision, 17);
        assert_eq!(packet.changed_slots.len(), 1);
        assert_eq!(packet.changed_slots[0].slot, 1);
        assert_eq!(packet.payload()["cursorItem"]["itemCount"], 16);
    }

    #[test]
    fn right_pickup_takes_ceiling_half_and_right_place_adds_one() {
        let mut container = ContainerState::new(0, 1, 3);
        container.slots[0] = stack(4, 5);
        container
            .click(0, 1, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();
        assert_eq!(container.cursor.count, 3);
        assert_eq!(container.slots[0].count, 2);

        container
            .click(1, 1, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();
        assert_eq!(container.slots[1].count, 1);
        assert_eq!(container.cursor.count, 2);
    }

    #[test]
    fn blocked_item_slot_rejects_only_the_configured_ids() {
        let mut rule = SlotRule {
            blocked_item_ids: Some(std::sync::Arc::new(std::collections::HashSet::from([
                12, 13,
            ]))),
            ..SlotRule::default()
        };

        assert!(!rule.can_insert_stack(&stack(12, 1)));
        assert!(!rule.can_insert_stack(&stack(13, 1)));
        assert!(rule.can_insert_stack(&stack(14, 1)));
        assert!(rule.can_insert_stack(&stack(1_000_000, 1)));

        rule.allowed_item_ids = Some(std::sync::Arc::new(std::collections::HashSet::from([
            13, 14,
        ])));
        assert!(!rule.can_insert_stack(&stack(12, 1)));
        assert!(!rule.can_insert_stack(&stack(13, 1)));
        assert!(rule.can_insert_stack(&stack(14, 1)));
        assert!(!rule.can_insert_stack(&stack(15, 1)));
    }

    #[test]
    fn furnace_fuel_slot_rejects_items_outside_the_synced_fuel_allowlist() {
        let fuel_id = 803;
        let mut container = ContainerState::new(2, 1, 3);
        container.rules[1].allowed_item_ids =
            Some(std::sync::Arc::new(std::collections::HashSet::from([
                fuel_id,
            ])));
        container.cursor = stack(1, 3);

        container
            .click(1, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();

        assert!(container.slots[1].is_empty());
        assert_eq!(container.cursor.count, 3);

        container.cursor = stack(fuel_id, 3);
        container
            .click(1, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();
        assert_eq!(container.slots[1].count, 3);
        assert!(container.cursor.is_empty());
    }

    #[test]
    fn furnace_fuel_slot_caps_empty_buckets_at_one() {
        let bucket_id = super::vanilla_item_id("bucket").unwrap();
        let mut container = ContainerState::new(2, 1, 3);
        container.rules[1].max_count_by_item = Some((bucket_id, 1));
        container.cursor = stack(bucket_id, 3);

        container
            .click(1, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.slots[1].count, 1);
        assert_eq!(container.cursor.count, 2);
    }

    #[test]
    fn matching_stack_merges_only_up_to_slot_limit() {
        let mut container = ContainerState::new(0, 8, 2);
        container.slots[0] = stack(7, 60);
        container.cursor = stack(7, 10);
        container.rules[0] = SlotRule {
            can_take: true,
            can_insert: true,
            max_count: 64,
            max_count_by_item: None,
            allowed_item_ids: None,
            blocked_item_ids: None,
            insert_predicate: None,
        };
        container
            .click(0, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();
        assert_eq!(container.slots[0].count, 64);
        assert_eq!(container.cursor.count, 6);
    }

    #[test]
    fn vanilla_item_stack_limit_caps_inventory_merge() {
        let mut container = ContainerState::new(0, 4, 1);
        container.slots[0] = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 15,
            "itemId": 908
        }))
        .unwrap();
        container.cursor = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 4,
            "itemId": 908
        }))
        .unwrap();

        container
            .click(0, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.slots[0].count, 16);
        assert_eq!(container.cursor.count, 3);
        assert_eq!(container.slots[0].max_count, 16);
    }

    #[test]
    fn max_stack_size_component_caps_inventory_merge() {
        let stack_with_limit = |count| {
            ItemStack::from_wire(&serde_json::json!({
                "itemCount": count,
                "itemId": 1,
                "components": [{
                    "type": "minecraft:max_stack_size",
                    "data": 8
                }]
            }))
            .unwrap()
        };
        let mut container = ContainerState::new(0, 5, 1);
        container.slots[0] = stack_with_limit(7);
        container.cursor = stack_with_limit(3);

        container
            .click(0, 0, SlotClickAction::Pickup, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.slots[0].count, 8);
        assert_eq!(container.cursor.count, 2);
        assert_eq!(container.slots[0].max_count, 8);
    }

    #[test]
    fn shift_click_uses_supplied_screen_handler_destination_order() {
        let mut container = ContainerState::new(1, 9, 5);
        container.slots[0] = stack(3, 20);
        container.slots[2] = stack(3, 60);
        let packet = container
            .click(0, 0, SlotClickAction::QuickMove, false, &mut [], &[2, 4, 3])
            .unwrap();
        assert!(container.slots[0].is_empty());
        assert_eq!(container.slots[2].count, 64);
        assert_eq!(container.slots[4].count, 16);
        assert_eq!(packet.changed_slots.len(), 3);
    }

    #[test]
    fn quick_move_fills_multiple_empty_slots_after_merging() {
        let stack_with_limit = |count| {
            ItemStack::from_wire(&serde_json::json!({
                "itemCount": count,
                "itemId": 1,
                "components": [{
                    "type": "minecraft:max_stack_size",
                    "data": 99
                }]
            }))
            .unwrap()
        };
        let mut container = ContainerState::new(0, 4, 4);
        container.slots[0] = stack_with_limit(99);
        container.slots[1] = stack_with_limit(60);
        container.rules[1].max_count = 64;
        container.rules[2].max_count = 64;
        container.rules[3].max_count = 64;

        let packet = container
            .click(0, 0, SlotClickAction::QuickMove, false, &mut [], &[1, 2, 3])
            .unwrap();

        assert_eq!(
            container.slots[1].count, 64,
            "merge pass fills the matching stack first"
        );
        assert_eq!(
            container.slots[2].count, 64,
            "remainder fills the first empty slot"
        );
        assert_eq!(
            container.slots[3].count, 31,
            "remaining items continue into the next eligible empty slot"
        );
        assert!(container.slots[0].is_empty());
        assert_eq!(packet.changed_slots.len(), 4);
    }

    #[test]
    fn quick_move_merges_existing_stack_without_can_insert_gate() {
        let mut container = ContainerState::new(0, 1, 3);
        container.slots[0] = stack(1, 8);
        container.slots[1] = stack(1, 60);
        container.rules[1].can_insert = false;
        container.rules[1].max_count = 64;
        container.rules[2].can_insert = true;
        container.rules[2].max_count = 64;

        container
            .click(0, 0, SlotClickAction::QuickMove, false, &mut [], &[1, 2])
            .unwrap();

        // Vanilla merges into an existing matching stack regardless of
        // canInsert, then applies canInsert when considering empty slots.
        assert_eq!(container.slots[1].count, 64);
        assert_eq!(container.slots[2].count, 4);
        assert!(container.slots[0].is_empty());
    }

    #[test]
    fn quick_move_rejects_invalid_route_before_mutating_slots() {
        let mut container = ContainerState::new(0, 1, 3);
        container.slots[0] = stack(1, 8);
        let result = container.click(0, 0, SlotClickAction::QuickMove, false, &mut [], &[1, 3]);

        assert_eq!(
            result.unwrap_err(),
            super::InventoryError::SlotOutOfRange { slot: 3, length: 3 }
        );
        assert_eq!(container.slots[0].count, 8);
        assert!(container.slots[1].is_empty());
    }

    #[test]
    fn hotbar_swap_moves_item_to_player_inventory_slot() {
        let mut container = ContainerState::new(0, 0, 4);
        container.slots[1] = stack(9, 12);
        let mut player_inventory = vec![ItemStack::empty(); 41];
        player_inventory[2] = stack(10, 5);

        let packet = container
            .click(
                1,
                2,
                SlotClickAction::Swap,
                false,
                &mut player_inventory,
                &[],
            )
            .unwrap();
        assert_eq!(container.slots[1].item_id, 10);
        assert_eq!(player_inventory[2].item_id, 9);
        assert_eq!(packet.changed_slots.len(), 1);
    }

    #[test]
    fn creative_clone_populates_cursor_to_max_stack_size() {
        let mut container = ContainerState::new(0, 0, 2);
        container.slots[0] = stack(22, 3);
        container
            .click(0, 2, SlotClickAction::Clone, true, &mut [], &[])
            .unwrap();
        assert_eq!(container.cursor.count, 64);
        assert_eq!(container.slots[0].count, 3);
    }

    #[test]
    fn throw_one_or_all_mutates_only_selected_slot() {
        let mut container = ContainerState::new(0, 0, 2);
        container.slots[0] = stack(1, 8);
        container
            .click(0, 0, SlotClickAction::Throw, false, &mut [], &[])
            .unwrap();
        assert_eq!(container.slots[0].count, 7);
        container
            .click(0, 1, SlotClickAction::Throw, false, &mut [], &[])
            .unwrap();
        assert!(container.slots[0].is_empty());
    }

    #[test]
    fn quick_craft_distributes_left_drag_evenly() {
        let mut container = ContainerState::new(0, 0, 4);
        container.cursor = stack(2, 12);
        container
            .click(-999, 0, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap(); // stage 0
        container
            .click(0, 1, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap(); // stage 1, slot 0
        container
            .click(1, 1, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap(); // stage 1, slot 1
        let packet = container
            .click(-999, 2, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap(); // stage 2
        assert_eq!(container.slots[0].count, 6);
        assert_eq!(container.slots[1].count, 6);
        assert!(container.cursor.is_empty());
        assert_eq!(packet.changed_slots.len(), 2);
    }

    #[test]
    fn quick_craft_right_drag_unpacks_stage_and_mode_from_protocol_bits() {
        let mut container = ContainerState::new(0, 0, 2);
        container.cursor = stack(2, 5);

        // Right-drag encoding: start=4, add-slot=5, finish=6.
        container
            .click(-999, 4, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        container
            .click(0, 5, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        container
            .click(1, 5, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        let packet = container
            .click(-999, 6, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.slots[0].count, 1);
        assert_eq!(container.slots[1].count, 1);
        assert_eq!(container.cursor.count, 3);
        assert_eq!(packet.changed_slots.len(), 2);
    }

    #[test]
    fn quick_craft_respects_vanilla_and_component_stack_limits() {
        let bucket = || {
            ItemStack::from_wire(&serde_json::json!({
                "itemCount": 15,
                "itemId": 908
            }))
            .unwrap()
        };
        let mut vanilla = ContainerState::new(0, 1, 1);
        vanilla.slots[0] = bucket();
        vanilla.cursor = ItemStack::from_wire(&serde_json::json!({
            "itemCount": 4,
            "itemId": 908
        }))
        .unwrap();

        // Survival left-drag: start, select the slot, finish.
        vanilla
            .click(-999, 0, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        vanilla
            .click(0, 1, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        vanilla
            .click(-999, 2, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();

        assert_eq!(vanilla.slots[0].count, 16);
        assert_eq!(vanilla.cursor.count, 3);

        let component_stack = |count| {
            ItemStack::from_wire(&serde_json::json!({
                "itemCount": count,
                "itemId": 1,
                "components": [{
                    "type": "minecraft:max_stack_size",
                    "data": 8
                }]
            }))
            .unwrap()
        };
        let mut overridden = ContainerState::new(0, 2, 1);
        overridden.slots[0] = component_stack(7);
        overridden.cursor = component_stack(3);
        overridden
            .click(-999, 0, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        overridden
            .click(0, 1, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();
        overridden
            .click(-999, 2, SlotClickAction::QuickCraft, false, &mut [], &[])
            .unwrap();

        assert_eq!(overridden.slots[0].count, 8);
        assert_eq!(overridden.cursor.count, 2);
    }

    #[test]
    fn pickup_all_collects_partial_stacks_before_full_stacks_up_to_cursor_limit() {
        let mut container = ContainerState::new(0, 0, 4);
        container.cursor = stack(1, 5);
        container.slots[0] = stack(1, 64);
        container.slots[1] = stack(1, 20);
        container.slots[2] = stack(1, 30);

        let packet = container
            .click(3, 0, SlotClickAction::PickupAll, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.cursor.count, 64);
        assert_eq!(container.slots[0].count, 55);
        assert!(container.slots[1].is_empty());
        assert!(container.slots[2].is_empty());
        assert!(container.slots[3].is_empty());
        assert_eq!(packet.cursor.count, 64);
        assert_eq!(packet.changed_slots.len(), 3);
    }

    #[test]
    fn pickup_all_button_one_searches_in_reverse_order() {
        let mut container = ContainerState::new(0, 0, 3);
        container.cursor = stack(1, 45);
        container.slots[0] = stack(1, 10);
        container.slots[2] = stack(1, 20);

        container
            .click(1, 1, SlotClickAction::PickupAll, false, &mut [], &[])
            .unwrap();

        assert_eq!(container.cursor.count, 64);
        assert_eq!(container.slots[0].count, 10);
        assert_eq!(container.slots[2].count, 1);
    }

    #[test]
    fn full_sync_and_cursor_slot_update_follow_server_revision() {
        let mut container = ContainerState::new(3, 0, 2);
        container.apply_full_sync(7, vec![stack(1, 5), ItemStack::empty()], stack(2, 1));
        assert_eq!(container.revision, 7);
        assert_eq!(container.cursor.item_id, 2);
        container.apply_server_slot(8, 0, stack(4, 9));
        assert_eq!(container.revision, 8);
        assert_eq!(container.slots[0].item_id, 4);
    }
}
