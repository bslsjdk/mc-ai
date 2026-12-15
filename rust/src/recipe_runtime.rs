//! Recipe and fuel knowledge synchronized by the Vanilla 1.21.1 protocol.
//!
//! Furnace shift-click routing depends on the active recipe type and the
//! server-synchronized item tags. We only classify inputs after those sources
//! have arrived; missing knowledge is represented as unavailable, not guessed.

use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use serde_json::Value;
use thiserror::Error;

use crate::{
    player::inventory::{
        InventoryError, ItemStack, is_vanilla_item_id, vanilla_item_id, vanilla_item_max_stack_size,
    },
    world::registry::RegistryStore,
};

const VANILLA_DIRECT_FUELS: &[&str] = &[
    "lava_bucket",
    "coal_block",
    "blaze_rod",
    "coal",
    "charcoal",
    "bamboo_mosaic",
    "bamboo_mosaic_stairs",
    "bamboo_mosaic_slab",
    "note_block",
    "bookshelf",
    "chiseled_bookshelf",
    "lectern",
    "jukebox",
    "chest",
    "trapped_chest",
    "crafting_table",
    "daylight_detector",
    "bow",
    "fishing_rod",
    "ladder",
    "wooden_shovel",
    "wooden_sword",
    "wooden_hoe",
    "wooden_axe",
    "wooden_pickaxe",
    "stick",
    "bowl",
    "dried_kelp_block",
    "crossbow",
    "bamboo",
    "dead_bush",
    "scaffolding",
    "loom",
    "barrel",
    "cartography_table",
    "fletching_table",
    "smithing_table",
    "composter",
    "azalea",
    "flowering_azalea",
    "mangrove_roots",
];

/// Item-tag memberships consulted by Vanilla 1.21.1's fuel-time map.
const VANILLA_FUEL_TAGS: &[&str] = &[
    "minecraft:logs",
    "minecraft:bamboo_blocks",
    "minecraft:planks",
    "minecraft:wooden_stairs",
    "minecraft:wooden_slabs",
    "minecraft:wooden_trapdoors",
    "minecraft:wooden_pressure_plates",
    "minecraft:wooden_fences",
    "minecraft:fence_gates",
    "minecraft:banners",
    "minecraft:signs",
    "minecraft:hanging_signs",
    "minecraft:wooden_doors",
    "minecraft:boats",
    "minecraft:wool",
    "minecraft:wooden_buttons",
    "minecraft:saplings",
    "minecraft:wool_carpets",
];

const NON_FLAMMABLE_WOOD_TAG: &str = "minecraft:non_flammable_wood";

/// 1.21.1 recipe serializers whose input grid is not a crafting-table grid.
/// Unknown serializers are not assumed to be non-crafting: modded serializers
/// may implement arbitrary CraftingRecipe behavior.
const NON_CRAFTING_RECIPE_TYPES: &[&str] = &[
    "minecraft:campfire_cooking",
    "minecraft:stonecutting",
    "minecraft:smithing_transform",
    "minecraft:smithing_trim",
];

/// Built-in crafting serializers whose matching logic is hard-coded instead
/// of being represented by the shaped/shapeless ingredients in the packet.
const SPECIAL_CRAFTING_RECIPE_TYPES: &[&str] = &[
    "minecraft:crafting_special_armordye",
    "minecraft:crafting_special_bannerduplicate",
    "minecraft:crafting_special_banneraddpattern",
    "minecraft:crafting_special_bookcloning",
    "minecraft:crafting_special_firework_rocket",
    "minecraft:crafting_special_firework_star",
    "minecraft:crafting_special_firework_star_fade",
    "minecraft:crafting_special_mapcloning",
    "minecraft:crafting_special_mapextending",
    "minecraft:crafting_special_repairitem",
    "minecraft:crafting_special_shielddecoration",
    "minecraft:crafting_special_shulkerboxcoloring",
    "minecraft:crafting_special_suspiciousstew",
    "minecraft:crafting_special_tippedarrow",
    "minecraft:crafting_decorated_pot",
];

const DYE_ITEMS: &[&str] = &[
    "black_dye",
    "blue_dye",
    "brown_dye",
    "cyan_dye",
    "gray_dye",
    "green_dye",
    "light_blue_dye",
    "light_gray_dye",
    "lime_dye",
    "magenta_dye",
    "orange_dye",
    "pink_dye",
    "purple_dye",
    "red_dye",
    "white_dye",
    "yellow_dye",
];

const BANNER_ITEMS: &[&str] = &[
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

const LEATHER_ARMOR_ITEMS: &[&str] = &[
    "leather_helmet",
    "leather_chestplate",
    "leather_leggings",
    "leather_boots",
];

const SHULKER_BOX_ITEMS: &[&str] = &[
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

const SUSPICIOUS_STEW_FLOWERS: &[&str] = &[
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
];

const POTTERY_SHERDS: &[&str] = &[
    "angler_pottery_sherd",
    "archer_pottery_sherd",
    "arms_up_pottery_sherd",
    "blade_pottery_sherd",
    "brewer_pottery_sherd",
    "burn_pottery_sherd",
    "danger_pottery_sherd",
    "explorer_pottery_sherd",
    "flow_pottery_sherd",
    "friend_pottery_sherd",
    "guster_pottery_sherd",
    "heart_pottery_sherd",
    "heartbreak_pottery_sherd",
    "howl_pottery_sherd",
    "miner_pottery_sherd",
    "mourner_pottery_sherd",
    "plenty_pottery_sherd",
    "prize_pottery_sherd",
    "sheaf_pottery_sherd",
    "shelter_pottery_sherd",
    "skull_pottery_sherd",
    "snort_pottery_sherd",
];

fn grid_has_named_item(grid: &[ItemStack], name: &str) -> bool {
    vanilla_item_id(name).is_some_and(|item_id| {
        grid.iter()
            .any(|stack| !stack.is_empty() && stack.item_id == item_id)
    })
}

fn grid_has_any_named_item(grid: &[ItemStack], names: &[&str]) -> bool {
    names.iter().any(|name| grid_has_named_item(grid, name))
}

/// Return true when the current grid could satisfy one of the synchronized
/// hard-coded Vanilla crafting recipes. These predicates intentionally form
/// conservative supersets of the vanilla matchers: false positives merely
/// disable local prediction, while false negatives could invent an output.
fn special_crafting_recipe_may_match(recipe_type: &str, grid: &[ItemStack]) -> bool {
    match recipe_type {
        "minecraft:crafting_special_armordye" => {
            grid_has_any_named_item(grid, LEATHER_ARMOR_ITEMS)
                && grid_has_any_named_item(grid, DYE_ITEMS)
        }
        "minecraft:crafting_special_bannerduplicate" => grid_has_any_named_item(grid, BANNER_ITEMS),
        "minecraft:crafting_special_banneraddpattern" => {
            grid_has_any_named_item(grid, BANNER_ITEMS)
        }
        "minecraft:crafting_special_bookcloning" => {
            grid_has_named_item(grid, "written_book") || grid_has_named_item(grid, "book")
        }
        "minecraft:crafting_special_firework_rocket" => {
            grid_has_named_item(grid, "paper")
                && grid_has_named_item(grid, "gunpowder")
                && grid_has_named_item(grid, "firework_star")
        }
        "minecraft:crafting_special_firework_star" => {
            grid_has_named_item(grid, "gunpowder") && grid_has_any_named_item(grid, DYE_ITEMS)
        }
        "minecraft:crafting_special_firework_star_fade" => {
            grid_has_named_item(grid, "firework_star") && grid_has_any_named_item(grid, DYE_ITEMS)
        }
        "minecraft:crafting_special_mapcloning" => {
            grid_has_named_item(grid, "filled_map") && grid_has_named_item(grid, "map")
        }
        "minecraft:crafting_special_mapextending" => {
            grid_has_named_item(grid, "filled_map") && grid_has_named_item(grid, "paper")
        }
        "minecraft:crafting_special_repairitem" => grid.iter().enumerate().any(|(index, first)| {
            !first.is_empty()
                && first.max_count == 1
                && grid
                    .iter()
                    .skip(index + 1)
                    .any(|second| !second.is_empty() && second.item_id == first.item_id)
        }),
        "minecraft:crafting_special_shielddecoration" => {
            grid_has_named_item(grid, "shield") && grid_has_any_named_item(grid, BANNER_ITEMS)
        }
        "minecraft:crafting_special_shulkerboxcoloring" => {
            grid_has_any_named_item(grid, SHULKER_BOX_ITEMS)
                && grid_has_any_named_item(grid, DYE_ITEMS)
        }
        "minecraft:crafting_special_suspiciousstew" => {
            grid_has_named_item(grid, "bowl")
                && grid_has_any_named_item(grid, SUSPICIOUS_STEW_FLOWERS)
                && (grid_has_named_item(grid, "red_mushroom")
                    || grid_has_named_item(grid, "brown_mushroom"))
        }
        "minecraft:crafting_special_tippedarrow" => {
            grid_has_named_item(grid, "lingering_potion") && grid_has_named_item(grid, "arrow")
        }
        "minecraft:crafting_decorated_pot" => {
            grid_has_named_item(grid, "brick") || grid_has_any_named_item(grid, POTTERY_SHERDS)
        }
        _ => true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookingKind {
    Smelting,
    Blasting,
    Smoking,
}

impl CookingKind {
    fn from_recipe_type(value: &str) -> Option<Self> {
        match value {
            "minecraft:smelting" => Some(Self::Smelting),
            "minecraft:blasting" => Some(Self::Blasting),
            "minecraft:smoking" => Some(Self::Smoking),
            _ => None,
        }
    }
}

/// One Vanilla recipe ingredient, represented by the item IDs expanded by the
/// server in the declare_recipes packet. Components do not participate in
/// Vanilla Ingredient matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingIngredient {
    item_ids: Vec<i32>,
}

impl CraftingIngredient {
    pub fn item_ids(&self) -> &[i32] {
        &self.item_ids
    }

    fn is_empty(&self) -> bool {
        self.item_ids.is_empty()
    }

    fn matches(&self, stack: &ItemStack) -> bool {
        !stack.is_empty() && self.item_ids.binary_search(&stack.item_id).is_ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CraftingPattern {
    /// Entries arrive grouped as [gridWidth][gridHeight], but Vanilla's
    /// RawShapedRecipe stores the flattened ingredient list in row-major order.
    /// The parser normalizes this to [y][x] before a recipe is matched.
    Shaped {
        width: usize,
        height: usize,
        ingredients: Vec<Vec<CraftingIngredient>>,
    },
    Shapeless {
        ingredients: Vec<CraftingIngredient>,
    },
}

/// Result of consulting the pinned Vanilla 1.21.1 item remainder catalogue.
/// Unknown means the input is not a Vanilla item; modded remainder behavior
/// cannot be inferred from the local item table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CraftingRemainderKnowledge {
    KnownNone,
    Known(ItemStack),
    Unknown,
}

/// Mouse button used to take a crafting result from the output slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CraftingTakeButton {
    Left,
    Right,
}

/// Immutable prediction for one successful result-slot pickup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingTakePlan {
    /// Updated 3x3 crafting grid, in row-major slot order.
    pub crafting_grid: Vec<ItemStack>,
    /// Updated PlayerInventory layout: main 0..36, armor 36..40, offhand 40.
    pub player_inventory: Vec<ItemStack>,
    pub cursor: ItemStack,
    /// Portion of the output stack actually moved to the cursor.
    pub taken_output: ItemStack,
}

/// Complete client-side prediction for one vanilla crafting-result QUICK_MOVE.
/// The outer ScreenHandler loop may execute several quickMove callbacks inside
/// this single click; this plan models that whole loop before one packet is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingQuickMovePlan {
    pub crafting_grid: Vec<ItemStack>,
    pub player_inventory: Vec<ItemStack>,
    pub next_output: ItemStack,
    pub world_drops: Vec<ItemStack>,
    pub crafts_completed: usize,
    pub output_inserted: i32,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum CraftingTakeError {
    #[error("crafting grid must contain exactly 9 slots")]
    InvalidCraftingGrid,
    #[error("player inventory snapshot must contain exactly 41 slots")]
    InvalidPlayerInventory,
    #[error("selected hotbar slot must be in 0..9")]
    InvalidSelectedHotbarSlot,
    #[error("the current grid does not have exactly one known crafting recipe")]
    RecipeMatchUnavailable,
    #[error("the server output does not match the synchronized recipe result")]
    OutputMismatch,
    #[error("remainder behavior for crafting input slot {slot} is unknown")]
    UnknownRemainder { slot: usize },
    #[error("crafting remainder from input slot {slot} would be dropped by the server")]
    WorldDropRequired { slot: usize },
    #[error("crafting-result QUICK_MOVE exceeded the safe iteration limit of {limit}")]
    QuickMoveIterationLimit { limit: usize },
}

/// Insert an item into PlayerInventory using Vanilla 1.21.1's insertion order:
/// selected hotbar slot, offhand, then matching stacks in main-inventory order;
/// if no matching stack exists, use the first empty main-inventory slot.
/// Returns false if any part would be dropped into the world.
fn insert_crafting_remainder_into_player_inventory(
    inventory: &mut [ItemStack],
    selected_hotbar_slot: usize,
    incoming: &ItemStack,
) -> Option<ItemStack> {
    const MAIN_SLOTS: usize = 36;
    const OFFHAND_SLOT: usize = 40;
    const INVENTORY_SLOTS: usize = 41;
    const INVENTORY_STACK_LIMIT: i32 = 64;

    if incoming.is_empty() {
        return None;
    }
    if inventory.len() != INVENTORY_SLOTS || selected_hotbar_slot >= 9 {
        return Some(incoming.clone());
    }

    let mut remaining = incoming.count;
    while remaining > 0 {
        let merge_target = std::iter::once(selected_hotbar_slot)
            .chain(std::iter::once(OFFHAND_SLOT))
            .chain(0..MAIN_SLOTS)
            .find(|&index| {
                let existing = &inventory[index];
                !existing.is_empty()
                    && existing.same_item_and_components(incoming)
                    && existing.max_count > 1
                    && existing.count < existing.max_count.min(INVENTORY_STACK_LIMIT)
            });

        let target =
            merge_target.or_else(|| inventory[..MAIN_SLOTS].iter().position(ItemStack::is_empty));
        let Some(target) = target else {
            let mut leftover = incoming.clone();
            leftover.count = remaining;
            return Some(leftover);
        };

        let slot = &mut inventory[target];
        let slot_limit = if slot.is_empty() {
            incoming.max_count.min(INVENTORY_STACK_LIMIT)
        } else {
            slot.max_count.min(INVENTORY_STACK_LIMIT)
        };
        let room = (slot_limit - slot.count).max(0);
        let moved = remaining.min(room);
        if moved == 0 {
            let mut leftover = incoming.clone();
            leftover.count = remaining;
            return Some(leftover);
        }

        if slot.is_empty() {
            let mut inserted = incoming.clone();
            inserted.count = moved;
            *slot = inserted;
        } else {
            slot.count += moved;
        }
        remaining -= moved;
    }

    None
}

/// Apply ScreenHandler.insertItem's reverse traversal to the crafting menu's
/// visible 36 player slots. Existing stacks are merged first; any remainder
/// then goes into only the first eligible empty slot.
fn insert_crafting_quick_move_output(
    inventory: &mut [ItemStack],
    incoming: &ItemStack,
) -> ItemStack {
    const VISIBLE_PLAYER_SLOTS: usize = 36;
    const SLOT_STACK_LIMIT: i32 = 64;

    if incoming.is_empty() || inventory.len() != 41 {
        return incoming.clone();
    }

    // Crafting screen slots 45..=37 map to hotbar 8..=0; slots 36..=10
    // map to main inventory 35..=9.
    let targets = (0..9)
        .rev()
        .chain((9..VISIBLE_PLAYER_SLOTS).rev())
        .collect::<Vec<_>>();
    let mut remaining = incoming.clone();

    if incoming.max_count > 1 {
        for &index in &targets {
            let existing = &mut inventory[index];
            if existing.is_empty() || !existing.same_item_and_components(&remaining) {
                continue;
            }
            let limit = existing
                .max_count
                .min(remaining.max_count)
                .min(SLOT_STACK_LIMIT);
            let room = (limit - existing.count).max(0);
            let moved_count = remaining.count.min(room);
            if moved_count > 0 {
                existing.count += moved_count;
                remaining.count -= moved_count;
                if remaining.count == 0 {
                    remaining = ItemStack::empty();
                }
            }
            if remaining.is_empty() {
                return remaining;
            }
        }
    }

    for index in targets {
        if !inventory[index].is_empty() {
            continue;
        }
        let limit = remaining.max_count.min(SLOT_STACK_LIMIT);
        let placed_count = remaining.count.min(limit);
        let mut placed = remaining.clone();
        placed.count = placed_count;
        remaining.count -= placed_count;
        if remaining.count == 0 {
            remaining = ItemStack::empty();
        }
        inventory[index] = placed;
        break;
    }

    remaining
}

/// The complete set of fixed Item.Settings.recipeRemainder registrations in
/// Vanilla 1.21.1 Items.java. Recipe-specific/custom modded remainder logic is
/// intentionally outside this table.
const VANILLA_RECIPE_REMAINDERS: &[(&str, &str)] = &[
    ("water_bucket", "bucket"),
    ("lava_bucket", "bucket"),
    ("milk_bucket", "bucket"),
    ("dragon_breath", "glass_bottle"),
    ("honey_bottle", "glass_bottle"),
];

fn vanilla_recipe_remainders() -> &'static HashMap<i32, ItemStack> {
    static REMAINDERS: OnceLock<HashMap<i32, ItemStack>> = OnceLock::new();
    REMAINDERS.get_or_init(|| {
        VANILLA_RECIPE_REMAINDERS
            .iter()
            .map(|(input_name, remainder_name)| {
                let input_id = vanilla_item_id(input_name).unwrap_or_else(|| {
                    panic!("Vanilla 1.21.1 remainder input {input_name} is missing")
                });
                let remainder_id = vanilla_item_id(remainder_name).unwrap_or_else(|| {
                    panic!("Vanilla 1.21.1 remainder item {remainder_name} is missing")
                });
                let max_count = vanilla_item_max_stack_size(remainder_id);
                (input_id, ItemStack::new(remainder_id, 1, max_count))
            })
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CraftingRecipe {
    id: String,
    group: String,
    category: i32,
    pattern: CraftingPattern,
    result: ItemStack,
}

impl CraftingRecipe {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn group(&self) -> &str {
        &self.group
    }

    pub fn category(&self) -> i32 {
        self.category
    }

    pub fn result(&self) -> &ItemStack {
        &self.result
    }

    /// Canonical 3x3 placement for one recipe in row-major grid order.
    ///
    /// Each cell lists the acceptable item IDs; an empty list means the cell
    /// must stay empty. Shaped recipes are placed at the top-left origin
    /// without mirroring, which is always a valid Vanilla match. Shapeless
    /// recipes fill cells in row-major order. This is a placement hint for a
    /// client that wants to arrange ingredients; the server still decides what
    /// the grid crafts.
    pub fn placement_grid(&self) -> Vec<Vec<i32>> {
        let mut grid = vec![Vec::new(); 9];
        match &self.pattern {
            CraftingPattern::Shaped {
                width,
                height,
                ingredients,
            } => {
                for y in 0..*height {
                    for x in 0..*width {
                        grid[y * 3 + x] = ingredients[y][x].item_ids().to_vec();
                    }
                }
            }
            CraftingPattern::Shapeless { ingredients } => {
                for (cell, ingredient) in ingredients.iter().enumerate().take(9) {
                    grid[cell] = ingredient.item_ids().to_vec();
                }
            }
        }
        grid
    }

    /// Match a vanilla 3x3 crafting grid in row-major slot order.
    pub fn matches_grid(&self, grid: &[ItemStack]) -> bool {
        if grid.len() != 9 {
            return false;
        }
        match &self.pattern {
            CraftingPattern::Shaped {
                width,
                height,
                ingredients,
            } => {
                if ingredients
                    .iter()
                    .all(|row| row.iter().all(CraftingIngredient::is_empty))
                {
                    return false;
                }
                for offset_y in 0..=(3 - height) {
                    for offset_x in 0..=(3 - width) {
                        for mirrored in [false, true] {
                            let mut matches = true;
                            'cells: for grid_y in 0..3 {
                                for grid_x in 0..3 {
                                    let stack = &grid[grid_y * 3 + grid_x];
                                    let local_x = grid_x.checked_sub(offset_x);
                                    let local_y = grid_y.checked_sub(offset_y);
                                    let expected = match (local_x, local_y) {
                                        (Some(x), Some(y)) if x < *width && y < *height => {
                                            let recipe_x = if mirrored { width - 1 - x } else { x };
                                            Some(&ingredients[y][recipe_x])
                                        }
                                        _ => None,
                                    };
                                    match expected {
                                        Some(ingredient) if !ingredient.is_empty() => {
                                            if !ingredient.matches(stack) {
                                                matches = false;
                                                break 'cells;
                                            }
                                        }
                                        _ if !stack.is_empty() => {
                                            matches = false;
                                            break 'cells;
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            if matches {
                                return true;
                            }
                        }
                    }
                }
                false
            }
            CraftingPattern::Shapeless { ingredients } => {
                if ingredients.len() > 9 {
                    return false;
                }
                let occupied = grid
                    .iter()
                    .enumerate()
                    .filter_map(|(index, stack)| (!stack.is_empty()).then_some(index))
                    .collect::<Vec<_>>();
                if occupied.len() != ingredients.len() {
                    return false;
                }

                // Exact bipartite matching via a 9-bit subset DP. This avoids
                // greedy-order failures when ingredient alternatives overlap.
                let state_count = 1usize << occupied.len();
                let mut reachable = vec![false; state_count];
                reachable[0] = true;
                for ingredient in ingredients {
                    let mut next = vec![false; state_count];
                    for mask in 0..state_count {
                        if !reachable[mask] {
                            continue;
                        }
                        for (occupied_index, grid_index) in occupied.iter().copied().enumerate() {
                            let bit = 1usize << occupied_index;
                            if mask & bit == 0 && ingredient.matches(&grid[grid_index]) {
                                next[mask | bit] = true;
                            }
                        }
                    }
                    reachable = next;
                }
                reachable[state_count - 1]
            }
        }
    }
}

fn parse_crafting_ingredient(
    value: &Value,
    recipe: &str,
) -> Result<CraftingIngredient, RecipeRuntimeError> {
    let candidates = value
        .as_array()
        .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: recipe.to_owned(),
        })?;
    let mut item_ids = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let stack = ItemStack::from_wire(candidate)?;
        if !stack.is_empty() {
            item_ids.push(stack.item_id);
        }
    }
    item_ids.sort_unstable();
    item_ids.dedup();
    Ok(CraftingIngredient { item_ids })
}

fn parse_crafting_recipe(
    recipe: &Value,
    recipe_type: &str,
) -> Result<CraftingRecipe, RecipeRuntimeError> {
    let recipe_id = recipe
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: "<unnamed>".to_owned(),
        })?;
    let data = recipe
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: recipe_id.to_owned(),
        })?;
    let group = data
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let category = data
        .get("category")
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: recipe_id.to_owned(),
        })?;
    let result = ItemStack::from_wire(data.get("result").ok_or_else(|| {
        RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: recipe_id.to_owned(),
        }
    })?)?;
    if result.is_empty() {
        return Err(RecipeRuntimeError::InvalidCraftingRecipe {
            recipe: recipe_id.to_owned(),
        });
    }

    let pattern = match recipe_type {
        "minecraft:crafting_shaped" => {
            let width = data
                .get("gridWidth")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| (1..=3).contains(value))
                .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
                    recipe: recipe_id.to_owned(),
                })?;
            let height = data
                .get("gridHeight")
                .and_then(Value::as_u64)
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| (1..=3).contains(value))
                .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
                    recipe: recipe_id.to_owned(),
                })?;
            let columns = data
                .get("ingredients")
                .and_then(Value::as_array)
                .filter(|columns| columns.len() == width)
                .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
                    recipe: recipe_id.to_owned(),
                })?;
            let mut wire_groups = Vec::with_capacity(width);
            for group in columns {
                let cells = group
                    .as_array()
                    .filter(|cells| cells.len() == height)
                    .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
                        recipe: recipe_id.to_owned(),
                    })?;
                let mut parsed_group = Vec::with_capacity(height);
                for cell in cells {
                    parsed_group.push(parse_crafting_ingredient(cell, recipe_id)?);
                }
                wire_groups.push(parsed_group);
            }

            // The packet schema groups the flat ingredient stream into
            // gridWidth groups of gridHeight entries. RawShapedRecipe writes
            // that same stream row-major (x changes before y), so regroup it
            // as rows before matching against the 3x3 inventory.
            let mut rows = Vec::with_capacity(height);
            for y in 0..height {
                let mut row = Vec::with_capacity(width);
                for x in 0..width {
                    let flat_index = y * width + x;
                    let group_index = flat_index / height;
                    let cell_index = flat_index % height;
                    row.push(wire_groups[group_index][cell_index].clone());
                }
                rows.push(row);
            }
            CraftingPattern::Shaped {
                width,
                height,
                ingredients: rows,
            }
        }
        "minecraft:crafting_shapeless" => {
            let values = data
                .get("ingredients")
                .and_then(Value::as_array)
                .filter(|values| (1..=9).contains(&values.len()))
                .ok_or_else(|| RecipeRuntimeError::InvalidCraftingRecipe {
                    recipe: recipe_id.to_owned(),
                })?;
            let mut parsed = Vec::with_capacity(values.len());
            for value in values {
                let ingredient = parse_crafting_ingredient(value, recipe_id)?;
                if ingredient.is_empty() {
                    return Err(RecipeRuntimeError::InvalidCraftingRecipe {
                        recipe: recipe_id.to_owned(),
                    });
                }
                parsed.push(ingredient);
            }
            CraftingPattern::Shapeless {
                ingredients: parsed,
            }
        }
        _ => {
            return Err(RecipeRuntimeError::InvalidCraftingRecipe {
                recipe: recipe_id.to_owned(),
            });
        }
    };

    Ok(CraftingRecipe {
        id: recipe_id.to_owned(),
        group,
        category,
        pattern,
        result,
    })
}

#[derive(Debug, Error)]
pub enum RecipeRuntimeError {
    #[error("declare_recipes packet is missing a valid recipes array")]
    InvalidRecipes,
    #[error("cooking recipe {recipe} is missing a valid ingredient list")]
    InvalidIngredient { recipe: String },
    #[error("stonecutting recipe {recipe} is missing a valid result stack")]
    InvalidStonecuttingResult { recipe: String },
    #[error("crafting recipe {recipe} has an invalid or unsupported wire layout")]
    InvalidCraftingRecipe { recipe: String },
    #[error(transparent)]
    Stack(#[from] InventoryError),
}

/// One server-declared Stonecutter recipe, preserving declaration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StonecuttingRecipe {
    pub name: String,
    pub ingredient_item_ids: Vec<i32>,
    pub result: ItemStack,
}

/// Synchronized recipe inputs and item fuel classification for Vanilla menus.
///
/// Recipe ingredient IDs come from the decoded declare_recipes packet.
/// Fuel item IDs are the union of Vanilla's direct fuel list and its item tags,
/// excluding minecraft:non_flammable_wood from the tag-derived part.
#[derive(Debug, Default)]
pub struct RecipeRuntime {
    smelting_inputs: HashSet<i32>,
    blasting_inputs: HashSet<i32>,
    smoking_inputs: HashSet<i32>,
    recipes_received: bool,
    crafting_recipes: Vec<CraftingRecipe>,
    stonecutting_inputs: HashSet<i32>,
    stonecutting_recipes: Vec<StonecuttingRecipe>,
    special_crafting_recipe_types: HashSet<String>,
    unsupported_crafting_recipe_types: HashSet<String>,
    fuel_items: HashSet<i32>,
    fuel_tags_ready: bool,
}

impl RecipeRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// Atomically replace cooking-recipe input sets from packet_declare_recipes.
    ///
    /// The protocol's ingredient value is an array of expanded ItemStack
    /// values. Vanilla Ingredient matching checks item identity, not components,
    /// so item registry IDs are the correct compact representation.
    pub fn apply_declare_recipes(&mut self, packet: &Value) -> Result<usize, RecipeRuntimeError> {
        let recipes = packet
            .get("recipes")
            .and_then(Value::as_array)
            .ok_or(RecipeRuntimeError::InvalidRecipes)?;

        let mut smelting = HashSet::new();
        let mut blasting = HashSet::new();
        let mut smoking = HashSet::new();
        let mut crafting = Vec::new();
        let mut stonecutting_inputs = HashSet::new();
        let mut stonecutting_recipes = Vec::new();
        let mut special_crafting = HashSet::new();
        let mut unsupported_crafting_types = HashSet::new();
        let mut cooking_recipe_count = 0;

        for recipe in recipes {
            let Some(recipe_type) = recipe.get("type").and_then(Value::as_str) else {
                unsupported_crafting_types.insert("<missing recipe type>".to_owned());
                continue;
            };

            if let Some(kind) = CookingKind::from_recipe_type(recipe_type) {
                let recipe_name = recipe
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("<unnamed>")
                    .to_owned();
                let ingredient = recipe
                    .get("data")
                    .and_then(|data| data.get("ingredient"))
                    .and_then(Value::as_array)
                    .ok_or_else(|| RecipeRuntimeError::InvalidIngredient {
                        recipe: recipe_name.clone(),
                    })?;

                let destination = match kind {
                    CookingKind::Smelting => &mut smelting,
                    CookingKind::Blasting => &mut blasting,
                    CookingKind::Smoking => &mut smoking,
                };
                for stack in ingredient {
                    let stack = ItemStack::from_wire(stack)?;
                    if !stack.is_empty() {
                        destination.insert(stack.item_id);
                    }
                }
                cooking_recipe_count += 1;
                continue;
            }

            if recipe_type == "minecraft:stonecutting" {
                let recipe_name = recipe
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("<unnamed>")
                    .to_owned();
                let ingredient = recipe
                    .get("data")
                    .and_then(|data| data.get("ingredient"))
                    .and_then(Value::as_array)
                    .ok_or_else(|| RecipeRuntimeError::InvalidIngredient {
                        recipe: recipe_name.clone(),
                    })?;
                let mut ingredient_item_ids = Vec::with_capacity(ingredient.len());
                for stack in ingredient {
                    let stack = ItemStack::from_wire(stack)?;
                    if !stack.is_empty() {
                        stonecutting_inputs.insert(stack.item_id);
                        if !ingredient_item_ids.contains(&stack.item_id) {
                            ingredient_item_ids.push(stack.item_id);
                        }
                    }
                }
                let result = recipe
                    .get("data")
                    .and_then(|data| data.get("result"))
                    .ok_or_else(|| RecipeRuntimeError::InvalidStonecuttingResult {
                        recipe: recipe_name.clone(),
                    })?;
                let result = ItemStack::from_wire(result)?;
                if result.is_empty() {
                    return Err(RecipeRuntimeError::InvalidStonecuttingResult {
                        recipe: recipe_name.clone(),
                    });
                }
                stonecutting_recipes.push(StonecuttingRecipe {
                    name: recipe_name,
                    ingredient_item_ids,
                    result,
                });
                continue;
            }

            if matches!(
                recipe_type,
                "minecraft:crafting_shaped" | "minecraft:crafting_shapeless"
            ) {
                crafting.push(parse_crafting_recipe(recipe, recipe_type)?);
            } else if SPECIAL_CRAFTING_RECIPE_TYPES.contains(&recipe_type) {
                special_crafting.insert(recipe_type.to_owned());
            } else if !NON_CRAFTING_RECIPE_TYPES.contains(&recipe_type) {
                // An unknown serializer may be a custom CraftingRecipe. Keep
                // the snapshot, but refuse local result prediction until its
                // matching behavior is explicitly modeled.
                unsupported_crafting_types.insert(recipe_type.to_owned());
            }
        }

        // All packet sections are parsed into temporary collections first.
        // A malformed entry must not partially replace the previous snapshot.
        self.smelting_inputs = smelting;
        self.blasting_inputs = blasting;
        self.smoking_inputs = smoking;
        self.crafting_recipes = crafting;
        self.stonecutting_inputs = stonecutting_inputs;
        self.stonecutting_recipes = stonecutting_recipes;
        self.special_crafting_recipe_types = special_crafting;
        self.unsupported_crafting_recipe_types = unsupported_crafting_types;
        self.recipes_received = true;
        Ok(cooking_recipe_count)
    }

    /// Rebuild the Vanilla fuel membership set from the synced item tags.
    ///
    /// Returns false until every tag used by the 1.21.1 fuel map is available.
    /// Directly registered Vanilla fuels are still collected, but callers must
    /// not classify arbitrary inputs while fuel_tags_ready is false.
    pub fn refresh_fuel_items(&mut self, registries: &RegistryStore) -> bool {
        let mut fuel_items = VANILLA_DIRECT_FUELS
            .iter()
            .map(|name| {
                vanilla_item_id(name).unwrap_or_else(|| {
                    panic!("Vanilla 1.21.1 direct fuel {name} is missing from items.json")
                })
            })
            .collect::<HashSet<_>>();

        let Some(non_flammable_wood) = registries.tag("minecraft:item", NON_FLAMMABLE_WOOD_TAG)
        else {
            self.fuel_items = fuel_items;
            self.fuel_tags_ready = false;
            return false;
        };
        let non_flammable_wood = non_flammable_wood.iter().copied().collect::<HashSet<_>>();

        for tag_name in VANILLA_FUEL_TAGS {
            let Some(entries) = registries.tag("minecraft:item", tag_name) else {
                self.fuel_items = fuel_items;
                self.fuel_tags_ready = false;
                return false;
            };
            fuel_items.extend(
                entries
                    .iter()
                    .copied()
                    .filter(|item_id| !non_flammable_wood.contains(item_id)),
            );
        }

        self.fuel_items = fuel_items;
        self.fuel_tags_ready = true;
        true
    }

    pub fn recipes_received(&self) -> bool {
        self.recipes_received
    }

    /// Plan one ordinary left/right pickup of the crafting result.
    ///
    /// This deliberately does not handle Quick Move, repeated crafting, drops,
    /// creative inventory semantics or modded recipe hooks. It is a pure
    /// transaction: errors never mutate any caller-owned inventory state.
    pub fn plan_crafting_result_take(
        &self,
        crafting_grid: &[ItemStack],
        output: &ItemStack,
        cursor: &ItemStack,
        player_inventory: &[ItemStack],
        selected_hotbar_slot: usize,
        button: CraftingTakeButton,
    ) -> Result<Option<CraftingTakePlan>, CraftingTakeError> {
        const CRAFTING_SLOTS: usize = 9;
        const PLAYER_INVENTORY_SLOTS: usize = 41;

        if crafting_grid.len() != CRAFTING_SLOTS {
            return Err(CraftingTakeError::InvalidCraftingGrid);
        }
        if player_inventory.len() != PLAYER_INVENTORY_SLOTS {
            return Err(CraftingTakeError::InvalidPlayerInventory);
        }
        if !self.crafting_grid_prediction_safe(crafting_grid) {
            return Err(CraftingTakeError::RecipeMatchUnavailable);
        }
        if selected_hotbar_slot >= 9 {
            return Err(CraftingTakeError::InvalidSelectedHotbarSlot);
        }
        if output.is_empty() {
            return Ok(None);
        }

        let recipe = self
            .unique_crafting_recipe(crafting_grid)
            .ok_or(CraftingTakeError::RecipeMatchUnavailable)?;
        if !recipe.result.same_item_and_components(output) || recipe.result.count != output.count {
            return Err(CraftingTakeError::OutputMismatch);
        }

        let taken_count = if cursor.is_empty() {
            match button {
                CraftingTakeButton::Left => output.count,
                CraftingTakeButton::Right => output.count / 2 + output.count % 2,
            }
        } else if cursor.same_item_and_components(output) {
            // CraftingResultSlot cannot be partially taken. With a non-empty
            // cursor the entire output must fit, regardless of mouse button.
            if output.count > cursor.max_count.saturating_sub(cursor.count) {
                return Ok(None);
            }
            output.count
        } else {
            return Ok(None);
        };

        let mut next_grid = crafting_grid.to_vec();
        let mut next_inventory = player_inventory.to_vec();
        let mut next_cursor = cursor.clone();
        let mut taken_output = output.clone();
        taken_output.count = taken_count;

        if next_cursor.is_empty() {
            next_cursor = taken_output.clone();
        } else {
            next_cursor.count += taken_count;
        }

        // CraftingRecipeInput.createPositioned trims only the empty outer
        // rows/columns. The matching grid has no occupied cells outside this
        // bounding rectangle; iterating it row-major preserves remainder order.
        let mut min_x = 3;
        let mut max_x = 0;
        let mut min_y = 3;
        let mut max_y = 0;
        for (index, stack) in crafting_grid.iter().enumerate() {
            if !stack.is_empty() {
                let x = index % 3;
                let y = index / 3;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let slot = y * 3 + x;
                let remainder = match self.crafting_remainder_for(&next_grid[slot]) {
                    CraftingRemainderKnowledge::KnownNone => None,
                    CraftingRemainderKnowledge::Known(stack) => Some(stack),
                    CraftingRemainderKnowledge::Unknown => {
                        return Err(CraftingTakeError::UnknownRemainder { slot });
                    }
                };

                if next_grid[slot].is_empty() {
                    continue;
                }

                next_grid[slot].count -= 1;
                if next_grid[slot].count <= 0 {
                    next_grid[slot] = ItemStack::empty();
                }

                let Some(mut remainder) = remainder else {
                    continue;
                };
                if next_grid[slot].is_empty() {
                    next_grid[slot] = remainder;
                } else if next_grid[slot].same_item_and_components(&remainder) {
                    remainder.count += next_grid[slot].count;
                    next_grid[slot] = remainder;
                } else if insert_crafting_remainder_into_player_inventory(
                    &mut next_inventory,
                    selected_hotbar_slot,
                    &remainder,
                )
                .is_some()
                {
                    return Err(CraftingTakeError::WorldDropRequired { slot });
                }
            }
        }

        Ok(Some(CraftingTakePlan {
            crafting_grid: next_grid,
            player_inventory: next_inventory,
            cursor: next_cursor,
            taken_output,
        }))
    }

    /// Simulate Vanilla 1.21.1's complete crafting-result QUICK_MOVE action.
    ///
    /// ScreenHandler.onSlotClick repeats CraftingScreenHandler.quickMove while
    /// the result slot still contains the same item type. Consequently one
    /// network click can craft many times. This method predicts the whole
    /// client-side loop as one transaction; the caller sends one packet and
    /// then reconciles against the server's authoritative updates.
    pub fn plan_crafting_result_quick_move(
        &self,
        crafting_grid: &[ItemStack],
        output: &ItemStack,
        player_inventory: &[ItemStack],
        selected_hotbar_slot: usize,
    ) -> Result<CraftingQuickMovePlan, CraftingTakeError> {
        const CRAFTING_SLOTS: usize = 9;
        const PLAYER_INVENTORY_SLOTS: usize = 41;
        const MAX_QUICK_MOVE_ITERATIONS: usize = 1024;

        if crafting_grid.len() != CRAFTING_SLOTS {
            return Err(CraftingTakeError::InvalidCraftingGrid);
        }
        if player_inventory.len() != PLAYER_INVENTORY_SLOTS {
            return Err(CraftingTakeError::InvalidPlayerInventory);
        }
        if selected_hotbar_slot >= 9 {
            return Err(CraftingTakeError::InvalidSelectedHotbarSlot);
        }

        let mut next_grid = crafting_grid.to_vec();
        let mut next_inventory = player_inventory.to_vec();
        let mut next_output = output.clone();
        let mut world_drops = Vec::new();
        let mut crafts_completed = 0;
        let mut output_inserted = 0;

        if output.is_empty() {
            return Ok(CraftingQuickMovePlan {
                crafting_grid: next_grid,
                player_inventory: next_inventory,
                next_output,
                world_drops,
                crafts_completed,
                output_inserted,
            });
        }

        let initial_recipe = self
            .unique_crafting_recipe(crafting_grid)
            .ok_or(CraftingTakeError::RecipeMatchUnavailable)?;
        if !initial_recipe.result.same_item_and_components(output)
            || initial_recipe.result.count != output.count
        {
            return Err(CraftingTakeError::OutputMismatch);
        }

        for _ in 0..MAX_QUICK_MOVE_ITERATIONS {
            if next_output.is_empty() {
                break;
            }

            // Vanilla ScreenHandler.insertItem returns false only when no
            // item moved. If it moved part of the result, Vanilla still takes
            // one recipe and drops the uninserted output remainder.
            let leftover_output =
                insert_crafting_quick_move_output(&mut next_inventory, &next_output);
            let moved_count = next_output.count - leftover_output.count;
            if moved_count <= 0 {
                break;
            }
            output_inserted += moved_count;
            if !leftover_output.is_empty() {
                world_drops.push(leftover_output);
            }

            self.consume_one_crafting_input(
                &mut next_grid,
                &mut next_inventory,
                selected_hotbar_slot,
                &mut world_drops,
            )?;
            crafts_completed += 1;

            // CraftingScreenHandler.onContentChanged recomputes the result
            // after the input removals. The enclosing ScreenHandler loop
            // repeats only while the next result has the same item ID as the
            // previous QUICK_MOVE source stack (components/count are ignored).
            next_output = self.crafting_result_for_grid(&next_grid)?;
            if next_output.is_empty() || next_output.item_id != output.item_id {
                break;
            }
        }

        if crafts_completed == MAX_QUICK_MOVE_ITERATIONS
            && !next_output.is_empty()
            && next_output.item_id == output.item_id
        {
            return Err(CraftingTakeError::QuickMoveIterationLimit {
                limit: MAX_QUICK_MOVE_ITERATIONS,
            });
        }

        Ok(CraftingQuickMovePlan {
            crafting_grid: next_grid,
            player_inventory: next_inventory,
            next_output,
            world_drops,
            crafts_completed,
            output_inserted,
        })
    }

    fn crafting_result_for_grid(&self, grid: &[ItemStack]) -> Result<ItemStack, CraftingTakeError> {
        if !self.crafting_grid_prediction_safe(grid) {
            return Err(CraftingTakeError::RecipeMatchUnavailable);
        }
        match self.matching_crafting_recipes(grid).as_slice() {
            [] => Ok(ItemStack::empty()),
            [recipe] => Ok(recipe.result().clone()),
            _ => Err(CraftingTakeError::RecipeMatchUnavailable),
        }
    }

    fn consume_one_crafting_input(
        &self,
        grid: &mut [ItemStack],
        player_inventory: &mut [ItemStack],
        selected_hotbar_slot: usize,
        world_drops: &mut Vec<ItemStack>,
    ) -> Result<(), CraftingTakeError> {
        // CraftingRecipeInput.createPositionedRecipeInput trims only empty
        // outer rows/columns. Its remainder list is row-major within this box.
        let mut min_x = 3;
        let mut max_x = 0;
        let mut min_y = 3;
        let mut max_y = 0;
        for (index, stack) in grid.iter().enumerate() {
            if !stack.is_empty() {
                min_x = min_x.min(index % 3);
                max_x = max_x.max(index % 3);
                min_y = min_y.min(index / 3);
                max_y = max_y.max(index / 3);
            }
        }

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let slot = y * 3 + x;
                let remainder = match self.crafting_remainder_for(&grid[slot]) {
                    CraftingRemainderKnowledge::KnownNone => None,
                    CraftingRemainderKnowledge::Known(stack) => Some(stack),
                    CraftingRemainderKnowledge::Unknown => {
                        return Err(CraftingTakeError::UnknownRemainder { slot });
                    }
                };

                if !grid[slot].is_empty() {
                    grid[slot].count -= 1;
                    if grid[slot].count <= 0 {
                        grid[slot] = ItemStack::empty();
                    }
                }

                let Some(mut remainder) = remainder else {
                    continue;
                };
                if grid[slot].is_empty() {
                    grid[slot] = remainder;
                } else if grid[slot].same_item_and_components(&remainder) {
                    // Vanilla increments the recipe remainder stack by the
                    // remaining input count without applying a slot cap here.
                    remainder.count += grid[slot].count;
                    grid[slot] = remainder;
                } else if let Some(leftover) = insert_crafting_remainder_into_player_inventory(
                    player_inventory,
                    selected_hotbar_slot,
                    &remainder,
                ) {
                    world_drops.push(leftover);
                }
            }
        }
        Ok(())
    }

    /// Resolve the fixed item-level remainder for one crafting ingredient.
    ///
    /// Empty stacks and Vanilla items without a registered remainder are
    /// known to leave nothing. Non-Vanilla IDs remain unknown until a server-
    /// negotiated modded item-behavior source is available.
    pub fn crafting_remainder_for(&self, ingredient: &ItemStack) -> CraftingRemainderKnowledge {
        if ingredient.is_empty() {
            return CraftingRemainderKnowledge::KnownNone;
        }
        if !is_vanilla_item_id(ingredient.item_id) {
            return CraftingRemainderKnowledge::Unknown;
        }

        vanilla_recipe_remainders()
            .get(&ingredient.item_id)
            .cloned()
            .map_or(
                CraftingRemainderKnowledge::KnownNone,
                CraftingRemainderKnowledge::Known,
            )
    }

    pub fn crafting_recipes(&self) -> &[CraftingRecipe] {
        &self.crafting_recipes
    }

    /// Synchronized item inputs for StonecutterScreenHandler.quickMove.
    /// None means the server recipe snapshot has not arrived yet.
    pub fn stonecutting_inputs(&self) -> Option<&HashSet<i32>> {
        self.recipes_received.then_some(&self.stonecutting_inputs)
    }

    pub fn is_stonecutting_input(&self, item_id: i32) -> Option<bool> {
        self.stonecutting_inputs()
            .map(|inputs| inputs.contains(&item_id))
    }

    /// Recipe candidates in the order received from the server. The order is
    /// the button index order consumed by StonecutterScreenHandler.onButtonClick.
    pub fn stonecutting_recipes_for_item(&self, item_id: i32) -> Option<Vec<&StonecuttingRecipe>> {
        self.recipes_received.then(|| {
            self.stonecutting_recipes
                .iter()
                .filter(|recipe| recipe.ingredient_item_ids.contains(&item_id))
                .collect()
        })
    }

    pub fn crafting_recipe_count(&self) -> usize {
        self.crafting_recipes.len()
    }

    /// Recipe serializer IDs whose client-side matching behavior is not modeled.
    pub fn unsupported_crafting_recipe_types(&self) -> &HashSet<String> {
        &self.unsupported_crafting_recipe_types
    }

    /// Known hard-coded Vanilla special serializers received from the server.
    pub fn special_crafting_recipe_types(&self) -> &HashSet<String> {
        &self.special_crafting_recipe_types
    }

    /// Whether all recipe types relevant to this particular grid are modeled.
    /// Known hard-coded Vanilla recipes are checked with conservative item
    /// predicates; unknown serializers disable prediction on the whole server.
    pub fn crafting_grid_prediction_safe(&self, grid: &[ItemStack]) -> bool {
        grid.len() == 9
            && self.unsupported_crafting_recipe_types.is_empty()
            && !self
                .special_crafting_recipe_types
                .iter()
                .any(|recipe_type| special_crafting_recipe_may_match(recipe_type, grid))
    }

    /// Return every recipe matching the supplied 3x3 grid. More than one
    /// result is treated as ambiguous by callers that need to predict output.
    pub fn matching_crafting_recipes(&self, grid: &[ItemStack]) -> Vec<&CraftingRecipe> {
        self.crafting_recipes
            .iter()
            .filter(|recipe| recipe.matches_grid(grid))
            .collect()
    }

    /// Return a recipe only when the synchronized recipe set has exactly one
    /// match. This prevents inventing an output when the local knowledge is
    /// ambiguous or incomplete.
    pub fn unique_crafting_recipe(&self, grid: &[ItemStack]) -> Option<&CraftingRecipe> {
        if !self.crafting_grid_prediction_safe(grid) {
            return None;
        }
        let mut matches = self.matching_crafting_recipes(grid);
        if matches.len() == 1 {
            matches.pop()
        } else {
            None
        }
    }

    pub fn fuel_tags_ready(&self) -> bool {
        self.fuel_tags_ready
    }

    pub fn fuel_items(&self) -> Option<&HashSet<i32>> {
        self.fuel_tags_ready.then_some(&self.fuel_items)
    }

    /// Return synchronized item-level inputs for a cooking menu.
    /// None means declare_recipes has not arrived; an empty set is a known
    /// recipe snapshot with no inputs for this cooking type.
    pub fn cooking_inputs(&self, kind: CookingKind) -> Option<&HashSet<i32>> {
        self.recipes_received.then_some(match kind {
            CookingKind::Smelting => &self.smelting_inputs,
            CookingKind::Blasting => &self.blasting_inputs,
            CookingKind::Smoking => &self.smoking_inputs,
        })
    }

    pub fn is_smeltable(&self, kind: CookingKind, item_id: i32) -> bool {
        self.cooking_inputs(kind)
            .is_some_and(|inputs| inputs.contains(&item_id))
    }

    /// None means the tag-backed fuel database has not finished synchronizing.
    pub fn is_fuel(&self, item_id: i32) -> Option<bool> {
        self.fuel_tags_ready
            .then(|| self.fuel_items.contains(&item_id))
    }

    pub fn cooking_input_count(&self, kind: CookingKind) -> usize {
        match kind {
            CookingKind::Smelting => self.smelting_inputs.len(),
            CookingKind::Blasting => self.blasting_inputs.len(),
            CookingKind::Smoking => self.smoking_inputs.len(),
        }
    }

    pub fn fuel_item_count(&self) -> usize {
        self.fuel_items.len()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{CookingKind, ItemStack, RecipeRuntime};
    use crate::player::inventory::vanilla_item_id;
    use crate::world::registry::RegistryStore;

    fn stack(item_id: i32) -> serde_json::Value {
        json!({ "itemCount": 1, "itemId": item_id })
    }

    fn full_fuel_tags() -> serde_json::Value {
        let mut tags = vec![json!({
            "tagName": "minecraft:non_flammable_wood",
            "entries": [1001]
        })];
        for name in super::VANILLA_FUEL_TAGS {
            tags.push(json!({
                "tagName": name,
                "entries": [1000, 1001]
            }));
        }
        json!({ "tags": [{ "tagType": "minecraft:item", "tags": tags }] })
    }

    #[test]
    fn declare_recipes_builds_stonecutting_input_set_and_tracks_readiness() {
        let mut recipes = RecipeRuntime::new();
        let stone_id = vanilla_item_id("stone").unwrap();
        let cobblestone_id = vanilla_item_id("cobblestone").unwrap();
        let dirt_id = vanilla_item_id("dirt").unwrap();

        assert_eq!(recipes.is_stonecutting_input(stone_id), None);
        let cooking_count = recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:stone_brick_slab_from_stone",
                        "type": "minecraft:stonecutting",
                        "data": {
                            "ingredient": [stack(stone_id), stack(cobblestone_id)],
                            "result": stack(vanilla_item_id("stone_brick_slab").unwrap())
                        }
                    },
                    {
                        "name": "minecraft:iron_from_iron_ore",
                        "type": "minecraft:smelting",
                        "data": { "ingredient": [stack(42)] }
                    }
                ]
            }))
            .unwrap();

        assert_eq!(cooking_count, 1);
        assert_eq!(recipes.is_stonecutting_input(stone_id), Some(true));
        assert_eq!(recipes.is_stonecutting_input(cobblestone_id), Some(true));
        assert_eq!(recipes.is_stonecutting_input(dirt_id), Some(false));

        let stone_candidates = recipes
            .stonecutting_recipes_for_item(stone_id)
            .expect("recipe snapshot is available");
        assert_eq!(stone_candidates.len(), 1);
        assert_eq!(
            stone_candidates[0].name,
            "minecraft:stone_brick_slab_from_stone"
        );
        assert_eq!(
            stone_candidates[0].result.item_id,
            vanilla_item_id("stone_brick_slab").unwrap()
        );
        assert!(
            recipes
                .stonecutting_recipes_for_item(dirt_id)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn declare_recipes_builds_separate_smelt_blast_and_smoke_item_sets() {
        let mut recipes = RecipeRuntime::new();
        let cooking = recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:iron_from_iron_ore",
                        "type": "minecraft:smelting",
                        "data": { "ingredient": [stack(42), stack(43)] }
                    },
                    {
                        "name": "minecraft:gold_from_gold_ore",
                        "type": "minecraft:blasting",
                        "data": { "ingredient": [stack(44)] }
                    },
                    {
                        "name": "minecraft:cooked_beef",
                        "type": "minecraft:smoking",
                        "data": { "ingredient": [stack(45)] }
                    },
                    {
                        "name": "minecraft:bread",
                        "type": "minecraft:crafting_shaped",
                        "data": {
                            "group": "",
                            "category": 0,
                            "gridWidth": 1,
                            "gridHeight": 1,
                            "ingredients": [[[stack(47)]]],
                            "result": stack(48),
                            "showNotification": false
                        }
                    },
                    {
                        "name": "minecraft:fish_over_campfire",
                        "type": "minecraft:campfire_cooking",
                        "data": { "ingredient": [stack(46)] }
                    }
                ]
            }))
            .unwrap();

        assert_eq!(cooking, 3);
        assert!(recipes.recipes_received());
        assert!(recipes.is_smeltable(CookingKind::Smelting, 42));
        assert!(recipes.is_smeltable(CookingKind::Smelting, 43));
        assert!(!recipes.is_smeltable(CookingKind::Blasting, 42));
        assert!(recipes.is_smeltable(CookingKind::Blasting, 44));
        assert!(recipes.is_smeltable(CookingKind::Smoking, 45));
        assert!(!recipes.is_smeltable(CookingKind::Smoking, 46));
    }

    #[test]
    fn special_vanilla_crafting_types_only_block_grids_they_may_match() {
        let oak_log = vanilla_item_id("oak_log").unwrap();
        let white_banner = vanilla_item_id("white_banner").unwrap();
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:test_log_recipe",
                        "type": "minecraft:crafting_shapeless",
                        "data": {
                            "group": "",
                            "category": 0,
                            "ingredients": [[stack(oak_log)]],
                            "result": stack(900)
                        }
                    },
                    {
                        "name": "minecraft:banner_duplicate",
                        "type": "minecraft:crafting_special_bannerduplicate"
                    },
                    {
                        "name": "minecraft:banner_add_pattern",
                        "type": "minecraft:crafting_special_banneraddpattern"
                    },
                    {
                        "name": "minecraft:decorated_pot",
                        "type": "minecraft:crafting_decorated_pot"
                    },
                    {
                        "name": "minecraft:campfire_example",
                        "type": "minecraft:campfire_cooking"
                    }
                ]
            }))
            .unwrap();

        let mut log_grid = vec![ItemStack::empty(); 9];
        log_grid[0] = ItemStack::new(oak_log, 1, 64);
        assert!(recipes.crafting_grid_prediction_safe(&log_grid));
        assert!(recipes.unique_crafting_recipe(&log_grid).is_some());

        let mut banner_grid = vec![ItemStack::empty(); 9];
        banner_grid[4] = ItemStack::new(white_banner, 1, 16);
        assert!(!recipes.crafting_grid_prediction_safe(&banner_grid));
        assert!(recipes.unique_crafting_recipe(&banner_grid).is_none());

        let brick = vanilla_item_id("brick").unwrap();
        let mut pot_grid = vec![ItemStack::empty(); 9];
        pot_grid[4] = ItemStack::new(brick, 1, 64);
        assert!(!recipes.crafting_grid_prediction_safe(&pot_grid));
    }

    #[test]
    fn unknown_recipe_serializer_disables_crafting_prediction_fail_closed() {
        let oak_log = vanilla_item_id("oak_log").unwrap();
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:test_log_recipe",
                        "type": "minecraft:crafting_shapeless",
                        "data": {
                            "group": "",
                            "category": 0,
                            "ingredients": [[stack(oak_log)]],
                            "result": stack(901)
                        }
                    },
                    {
                        "name": "example:custom_crafting",
                        "type": "example:custom_crafting"
                    }
                ]
            }))
            .unwrap();

        let mut grid = vec![ItemStack::empty(); 9];
        grid[0] = ItemStack::new(oak_log, 1, 64);
        assert!(!recipes.crafting_grid_prediction_safe(&grid));
        assert!(recipes.unique_crafting_recipe(&grid).is_none());
    }

    #[test]
    fn declare_recipes_preserves_shaped_and_shapeless_crafting_recipes() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:stick",
                        "type": "minecraft:crafting_shaped",
                        "data": {
                            "group": "wooden",
                            "category": 0,
                            "gridWidth": 1,
                            "gridHeight": 2,
                            "ingredients": [
                                [ [stack(10)], [stack(10)] ]
                            ],
                            "result": stack(11),
                            "showNotification": true
                        }
                    },
                    {
                        "name": "minecraft:torch",
                        "type": "minecraft:crafting_shapeless",
                        "data": {
                            "group": "",
                            "category": 1,
                            "ingredients": [ [stack(12), stack(13)], [stack(14)] ],
                            "result": stack(15)
                        }
                    }
                ]
            }))
            .unwrap();

        assert_eq!(recipes.crafting_recipe_count(), 2);
        let stick = &recipes.crafting_recipes()[0];
        assert_eq!(stick.id(), "minecraft:stick");
        assert_eq!(stick.group(), "wooden");
        assert_eq!(stick.category(), 0);
        assert_eq!(stick.result().item_id, 11);
        assert_eq!(stick.result().count, 1);
    }

    #[test]
    fn shaped_recipe_matches_offsets_mirroring_and_empty_cells() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_shaped",
                    "type": "minecraft:crafting_shaped",
                    "data": {
                        "group": "",
                        "category": 0,
                        "gridWidth": 2,
                        "gridHeight": 1,
                        "ingredients": [
                            [ [stack(20)] ],
                            [ [stack(21)] ]
                        ],
                        "result": stack(22),
                        "showNotification": false
                    }
                }]
            }))
            .unwrap();
        let recipe = &recipes.crafting_recipes()[0];

        let mut grid = vec![ItemStack::empty(); 9];
        grid[3] = ItemStack::new(21, 1, 64);
        grid[4] = ItemStack::new(20, 1, 64);
        assert!(recipe.matches_grid(&grid));

        grid[0] = ItemStack::new(99, 1, 64);
        assert!(!recipe.matches_grid(&grid));
        assert!(!recipe.matches_grid(&grid[..8]));
    }

    #[test]
    fn shaped_recipe_with_no_nonempty_ingredients_never_matches() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_empty_shaped",
                    "type": "minecraft:crafting_shaped",
                    "data": {
                        "group": "",
                        "category": 0,
                        "gridWidth": 1,
                        "gridHeight": 1,
                        "ingredients": [[[]]],
                        "result": stack(55),
                        "showNotification": false
                    }
                }]
            }))
            .unwrap();

        let grid = vec![ItemStack::empty(); 9];
        assert!(!recipes.crafting_recipes()[0].matches_grid(&grid));
    }

    #[test]
    fn shaped_wire_matrix_is_normalized_to_vanilla_row_major_order() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_asymmetric_square",
                    "type": "minecraft:crafting_shaped",
                    "data": {
                        "group": "",
                        "category": 0,
                        "gridWidth": 2,
                        "gridHeight": 2,
                        "ingredients": [
                            [ [stack(50)], [stack(51)] ],
                            [ [stack(52)], [stack(53)] ]
                        ],
                        "result": stack(54),
                        "showNotification": false
                    }
                }]
            }))
            .unwrap();
        let recipe = &recipes.crafting_recipes()[0];

        let mut row_major = vec![ItemStack::empty(); 9];
        row_major[0] = ItemStack::new(50, 1, 64);
        row_major[1] = ItemStack::new(51, 1, 64);
        row_major[3] = ItemStack::new(52, 1, 64);
        row_major[4] = ItemStack::new(53, 1, 64);
        assert!(recipe.matches_grid(&row_major));

        let mut transposed = vec![ItemStack::empty(); 9];
        transposed[0] = ItemStack::new(50, 1, 64);
        transposed[1] = ItemStack::new(52, 1, 64);
        transposed[3] = ItemStack::new(51, 1, 64);
        transposed[4] = ItemStack::new(53, 1, 64);
        assert!(!recipe.matches_grid(&transposed));

        let mut mirrored = vec![ItemStack::empty(); 9];
        mirrored[0] = ItemStack::new(51, 1, 64);
        mirrored[1] = ItemStack::new(50, 1, 64);
        mirrored[3] = ItemStack::new(53, 1, 64);
        mirrored[4] = ItemStack::new(52, 1, 64);
        assert!(recipe.matches_grid(&mirrored));

        let mut shifted = vec![ItemStack::empty(); 9];
        shifted[4] = ItemStack::new(50, 1, 64);
        shifted[5] = ItemStack::new(51, 1, 64);
        shifted[7] = ItemStack::new(52, 1, 64);
        shifted[8] = ItemStack::new(53, 1, 64);
        assert!(recipe.matches_grid(&shifted));
    }

    #[test]
    fn shapeless_matching_uses_exact_assignment_for_overlapping_alternatives() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_shapeless",
                    "type": "minecraft:crafting_shapeless",
                    "data": {
                        "group": "",
                        "category": 0,
                        "ingredients": [
                            [stack(30), stack(31)],
                            [stack(30)]
                        ],
                        "result": stack(32)
                    }
                }]
            }))
            .unwrap();

        let mut grid = vec![ItemStack::empty(); 9];
        grid[0] = ItemStack::new(30, 1, 64);
        grid[8] = ItemStack::new(31, 1, 64);
        let matched = recipes.unique_crafting_recipe(&grid).unwrap();
        assert_eq!(matched.id(), "minecraft:test_shapeless");

        grid[1] = ItemStack::new(30, 1, 64);
        assert!(recipes.unique_crafting_recipe(&grid).is_none());
    }

    #[test]
    fn malformed_crafting_recipe_does_not_replace_previous_snapshot() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:valid",
                    "type": "minecraft:crafting_shapeless",
                    "data": {
                        "group": "",
                        "category": 0,
                        "ingredients": [[stack(40)]],
                        "result": stack(41)
                    }
                }]
            }))
            .unwrap();

        let error = recipes.apply_declare_recipes(&json!({
            "recipes": [{
                "name": "minecraft:broken",
                "type": "minecraft:crafting_shaped",
                "data": {
                    "group": "",
                    "category": 0,
                    "gridWidth": 2,
                    "gridHeight": 1,
                    "ingredients": [[[stack(42)]]],
                    "result": stack(43)
                }
            }]
        }));
        assert!(error.is_err());
        assert_eq!(recipes.crafting_recipe_count(), 1);
        assert_eq!(recipes.crafting_recipes()[0].id(), "minecraft:valid");
    }

    #[test]
    fn vanilla_crafting_remainders_cover_bucket_and_bottle_items() {
        use super::CraftingRemainderKnowledge;

        let recipes = RecipeRuntime::new();
        let cases = [
            ("water_bucket", "bucket", 16),
            ("lava_bucket", "bucket", 16),
            ("milk_bucket", "bucket", 16),
            ("dragon_breath", "glass_bottle", 64),
            ("honey_bottle", "glass_bottle", 64),
        ];

        for (input_name, remainder_name, remainder_max_count) in cases {
            let input_id = vanilla_item_id(input_name).unwrap();
            let expected_remainder_id = vanilla_item_id(remainder_name).unwrap();
            let input = ItemStack::new(input_id, 1, 1);
            match recipes.crafting_remainder_for(&input) {
                CraftingRemainderKnowledge::Known(remainder) => {
                    assert_eq!(remainder.item_id, expected_remainder_id, "{input_name}");
                    assert_eq!(remainder.count, 1, "{input_name}");
                    assert_eq!(remainder.max_count, remainder_max_count, "{input_name}");
                }
                other => panic!("expected known remainder for {input_name}, got {other:?}"),
            }
        }
    }

    #[test]
    fn vanilla_items_without_remainders_are_distinguished_from_modded_unknowns() {
        use super::CraftingRemainderKnowledge;

        let recipes = RecipeRuntime::new();
        let oak_planks = ItemStack::new(vanilla_item_id("oak_planks").unwrap(), 4, 64);
        let empty = ItemStack::empty();
        let modded = ItemStack::new(1_000_000, 1, 64);

        assert_eq!(
            recipes.crafting_remainder_for(&oak_planks),
            CraftingRemainderKnowledge::KnownNone
        );
        assert_eq!(
            recipes.crafting_remainder_for(&empty),
            CraftingRemainderKnowledge::KnownNone
        );
        assert_eq!(
            recipes.crafting_remainder_for(&modded),
            CraftingRemainderKnowledge::Unknown
        );
    }

    fn crafting_recipe_runtime(
        input_item: i32,
        output_item: i32,
        output_count: i32,
    ) -> RecipeRuntime {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:test_single_ingredient",
                    "type": "minecraft:crafting_shapeless",
                    "data": {
                        "group": "",
                        "category": 0,
                        "ingredients": [[stack(input_item)]],
                        "result": {
                            "itemCount": output_count,
                            "itemId": output_item
                        }
                    }
                }]
            }))
            .unwrap();
        recipes
    }

    fn empty_player_inventory() -> Vec<ItemStack> {
        vec![ItemStack::empty(); 41]
    }

    #[test]
    fn result_pickup_left_and_right_consume_one_recipe_and_move_correct_output_count() {
        use super::CraftingTakeButton;

        let oak_log = vanilla_item_id("oak_log").unwrap();
        let recipes = crafting_recipe_runtime(oak_log, 60, 4);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(oak_log, 2, 64);
        let inventory = empty_player_inventory();
        let empty_cursor = ItemStack::empty();

        let left = recipes
            .plan_crafting_result_take(
                &grid,
                &ItemStack::new(60, 4, 64),
                &empty_cursor,
                &inventory,
                0,
                CraftingTakeButton::Left,
            )
            .unwrap()
            .unwrap();
        assert_eq!(left.taken_output.count, 4);
        assert_eq!(left.cursor.count, 4);
        assert_eq!(left.crafting_grid[4].count, 1);

        let right = recipes
            .plan_crafting_result_take(
                &grid,
                &ItemStack::new(60, 4, 64),
                &empty_cursor,
                &inventory,
                0,
                CraftingTakeButton::Right,
            )
            .unwrap()
            .unwrap();
        assert_eq!(right.taken_output.count, 2);
        assert_eq!(right.cursor.count, 2);
        assert_eq!(right.crafting_grid[4].count, 1);
    }

    #[test]
    fn result_pickup_returns_bucket_to_emptied_input_slot() {
        use super::CraftingTakeButton;

        let water_bucket = vanilla_item_id("water_bucket").unwrap();
        let recipes = crafting_recipe_runtime(water_bucket, 61, 1);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[2] = ItemStack::new(water_bucket, 1, 1);

        let plan = recipes
            .plan_crafting_result_take(
                &grid,
                &ItemStack::new(61, 1, 64),
                &ItemStack::empty(),
                &empty_player_inventory(),
                0,
                CraftingTakeButton::Left,
            )
            .unwrap()
            .unwrap();

        assert_eq!(
            plan.crafting_grid[2].item_id,
            vanilla_item_id("bucket").unwrap()
        );
        assert_eq!(plan.crafting_grid[2].count, 1);
        assert!(plan.player_inventory.iter().all(ItemStack::is_empty));
    }

    #[test]
    fn result_pickup_inserts_honey_bottle_remainder_using_player_inventory_order() {
        use super::CraftingTakeButton;

        let honey_bottle = vanilla_item_id("honey_bottle").unwrap();
        let glass_bottle = vanilla_item_id("glass_bottle").unwrap();
        let recipes = crafting_recipe_runtime(honey_bottle, 62, 1);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[0] = ItemStack::new(honey_bottle, 2, 16);

        let mut inventory = empty_player_inventory();
        inventory[0] = ItemStack::new(glass_bottle, 63, 64);
        inventory[40] = ItemStack::new(glass_bottle, 63, 64);

        let plan = recipes
            .plan_crafting_result_take(
                &grid,
                &ItemStack::new(62, 1, 64),
                &ItemStack::empty(),
                &inventory,
                0,
                CraftingTakeButton::Left,
            )
            .unwrap()
            .unwrap();

        assert_eq!(plan.crafting_grid[0].count, 1);
        assert_eq!(plan.player_inventory[0].count, 64);
        assert_eq!(plan.player_inventory[40].count, 63);
    }

    #[test]
    fn result_pickup_refuses_unknown_remainders_and_world_drops_without_mutation() {
        use super::{CraftingTakeButton, CraftingTakeError};

        let recipes = crafting_recipe_runtime(1_000_000, 63, 1);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(1_000_000, 1, 64);
        let inventory = empty_player_inventory();

        assert_eq!(
            recipes.plan_crafting_result_take(
                &grid,
                &ItemStack::new(63, 1, 64),
                &ItemStack::empty(),
                &inventory,
                0,
                CraftingTakeButton::Left,
            ),
            Err(CraftingTakeError::UnknownRemainder { slot: 4 })
        );

        let honey_bottle = vanilla_item_id("honey_bottle").unwrap();
        let full_recipes = crafting_recipe_runtime(honey_bottle, 64, 1);
        let mut honey_grid = vec![ItemStack::empty(); 9];
        honey_grid[4] = ItemStack::new(honey_bottle, 2, 16);
        let mut full_inventory = vec![ItemStack::new(65, 64, 64); 41];
        full_inventory[36..40].fill(ItemStack::empty());

        assert_eq!(
            full_recipes.plan_crafting_result_take(
                &honey_grid,
                &ItemStack::new(64, 1, 64),
                &ItemStack::empty(),
                &full_inventory,
                0,
                CraftingTakeButton::Left,
            ),
            Err(CraftingTakeError::WorldDropRequired { slot: 4 })
        );
        assert_eq!(honey_grid[4].count, 2);
        assert_eq!(full_inventory[0].count, 64);
    }

    #[test]
    fn result_pickup_with_nonempty_cursor_requires_the_entire_output_to_fit() {
        use super::CraftingTakeButton;

        let oak_log = vanilla_item_id("oak_log").unwrap();
        let recipes = crafting_recipe_runtime(oak_log, 66, 4);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[0] = ItemStack::new(oak_log, 1, 64);
        let inventory = empty_player_inventory();
        let output = ItemStack::new(66, 4, 64);

        let insufficient_cursor = ItemStack::new(66, 61, 64);
        assert!(
            recipes
                .plan_crafting_result_take(
                    &grid,
                    &output,
                    &insufficient_cursor,
                    &inventory,
                    0,
                    CraftingTakeButton::Left,
                )
                .unwrap()
                .is_none()
        );

        let sufficient_cursor = ItemStack::new(66, 60, 64);
        let plan = recipes
            .plan_crafting_result_take(
                &grid,
                &output,
                &sufficient_cursor,
                &inventory,
                0,
                CraftingTakeButton::Right,
            )
            .unwrap()
            .unwrap();
        assert_eq!(plan.cursor.count, 64);
        assert_eq!(plan.taken_output.count, 4);

        let other_cursor = ItemStack::new(67, 1, 64);
        assert!(
            recipes
                .plan_crafting_result_take(
                    &grid,
                    &output,
                    &other_cursor,
                    &inventory,
                    0,
                    CraftingTakeButton::Left,
                )
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn crafting_quick_move_repeats_until_recipe_exhaustion_and_merges_in_reverse_order() {
        let oak_log = vanilla_item_id("oak_log").unwrap();
        let oak_planks = vanilla_item_id("oak_planks").unwrap();
        let recipes = crafting_recipe_runtime(oak_log, oak_planks, 4);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(oak_log, 3, 64);

        let plan = recipes
            .plan_crafting_result_quick_move(
                &grid,
                &ItemStack::new(oak_planks, 4, 64),
                &empty_player_inventory(),
                0,
            )
            .unwrap();

        assert_eq!(plan.crafts_completed, 3);
        assert_eq!(plan.output_inserted, 12);
        assert!(plan.crafting_grid.iter().all(ItemStack::is_empty));
        assert!(plan.next_output.is_empty());
        assert_eq!(plan.player_inventory[8].item_id, oak_planks);
        assert_eq!(plan.player_inventory[8].count, 12);
        assert!(plan.world_drops.is_empty());
    }

    #[test]
    fn crafting_quick_move_partially_inserts_output_then_drops_the_overflow() {
        let oak_log = vanilla_item_id("oak_log").unwrap();
        let oak_planks = vanilla_item_id("oak_planks").unwrap();
        let stone = vanilla_item_id("stone").unwrap();
        let recipes = crafting_recipe_runtime(oak_log, oak_planks, 4);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(oak_log, 2, 64);
        let mut inventory = vec![ItemStack::new(stone, 64, 64); 41];
        inventory[8] = ItemStack::new(oak_planks, 62, 64);

        let plan = recipes
            .plan_crafting_result_quick_move(
                &grid,
                &ItemStack::new(oak_planks, 4, 64),
                &inventory,
                0,
            )
            .unwrap();

        assert_eq!(plan.crafts_completed, 1);
        assert_eq!(plan.output_inserted, 2);
        assert_eq!(plan.player_inventory[8].count, 64);
        assert_eq!(plan.world_drops.len(), 1);
        assert_eq!(plan.world_drops[0].item_id, oak_planks);
        assert_eq!(plan.world_drops[0].count, 2);
        assert_eq!(plan.crafting_grid[4].count, 1);
        assert_eq!(plan.next_output.item_id, oak_planks);
        assert_eq!(plan.next_output.count, 4);
    }

    #[test]
    fn crafting_quick_move_with_full_inventory_is_a_noop() {
        let oak_log = vanilla_item_id("oak_log").unwrap();
        let oak_planks = vanilla_item_id("oak_planks").unwrap();
        let stone = vanilla_item_id("stone").unwrap();
        let recipes = crafting_recipe_runtime(oak_log, oak_planks, 4);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(oak_log, 2, 64);
        let inventory = vec![ItemStack::new(stone, 64, 64); 41];
        let output = ItemStack::new(oak_planks, 4, 64);

        let plan = recipes
            .plan_crafting_result_quick_move(&grid, &output, &inventory, 0)
            .unwrap();

        assert_eq!(plan.crafts_completed, 0);
        assert_eq!(plan.output_inserted, 0);
        assert_eq!(plan.crafting_grid, grid);
        assert_eq!(plan.player_inventory, inventory);
        assert_eq!(plan.next_output, output);
        assert!(plan.world_drops.is_empty());
    }

    #[test]
    fn crafting_quick_move_inserts_remainders_using_player_inventory_order() {
        let water_bucket = vanilla_item_id("water_bucket").unwrap();
        let bucket = vanilla_item_id("bucket").unwrap();
        let oak_planks = vanilla_item_id("oak_planks").unwrap();
        let stone = vanilla_item_id("stone").unwrap();
        let recipes = crafting_recipe_runtime(water_bucket, oak_planks, 1);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(water_bucket, 2, 1);
        let mut inventory = vec![ItemStack::new(stone, 64, 64); 41];
        inventory[0] = ItemStack::new(bucket, 15, 16);
        inventory[8] = ItemStack::new(oak_planks, 62, 64);

        let plan = recipes
            .plan_crafting_result_quick_move(
                &grid,
                &ItemStack::new(oak_planks, 1, 64),
                &inventory,
                0,
            )
            .unwrap();

        assert_eq!(plan.crafts_completed, 2);
        assert_eq!(plan.output_inserted, 2);
        assert_eq!(plan.player_inventory[0].item_id, bucket);
        assert_eq!(plan.player_inventory[0].count, 16);
        assert_eq!(plan.player_inventory[8].item_id, oak_planks);
        assert_eq!(plan.player_inventory[8].count, 64);
        assert_eq!(plan.crafting_grid[4].item_id, bucket);
        assert_eq!(plan.crafting_grid[4].count, 1);
        assert!(plan.world_drops.is_empty());
    }

    #[test]
    fn crafting_quick_move_records_remainder_drops_and_preserves_item_counts() {
        let water_bucket = vanilla_item_id("water_bucket").unwrap();
        let bucket = vanilla_item_id("bucket").unwrap();
        let oak_planks = vanilla_item_id("oak_planks").unwrap();
        let stone = vanilla_item_id("stone").unwrap();
        let recipes = crafting_recipe_runtime(water_bucket, oak_planks, 1);
        let mut grid = vec![ItemStack::empty(); 9];
        grid[4] = ItemStack::new(water_bucket, 2, 1);
        let mut inventory = vec![ItemStack::new(stone, 64, 64); 41];
        inventory[8] = ItemStack::new(oak_planks, 62, 64);

        let plan = recipes
            .plan_crafting_result_quick_move(
                &grid,
                &ItemStack::new(oak_planks, 1, 64),
                &inventory,
                0,
            )
            .unwrap();

        assert_eq!(plan.crafts_completed, 2);
        assert_eq!(plan.output_inserted, 2);
        assert!(plan.crafting_grid[..4].iter().all(ItemStack::is_empty));
        assert_eq!(plan.crafting_grid[4].item_id, bucket);
        assert_eq!(plan.crafting_grid[4].count, 1);
        assert!(plan.crafting_grid[5..].iter().all(ItemStack::is_empty));
        assert!(plan.next_output.is_empty());
        assert_eq!(plan.player_inventory[8].count, 64);
        assert_eq!(plan.world_drops.len(), 1);
        assert_eq!(plan.world_drops[0].item_id, bucket);
        assert_eq!(plan.world_drops[0].count, 1);

        // Two consumed water buckets produce two empty buckets: one cannot
        // fit and becomes a world drop; the final one returns to its now-empty
        // crafting input slot, exactly as CraftingResultSlot.onTakeItem does.
        let dropped_buckets: i32 = plan.world_drops.iter().map(|drop| drop.count).sum();
        let grid_buckets: i32 = plan
            .crafting_grid
            .iter()
            .filter(|stack| stack.item_id == bucket)
            .map(|stack| stack.count)
            .sum();
        let stored_buckets: i32 = plan
            .player_inventory
            .iter()
            .filter(|stack| stack.item_id == bucket)
            .map(|stack| stack.count)
            .sum();
        assert_eq!(dropped_buckets + grid_buckets + stored_buckets, 2);
    }

    #[test]
    fn malformed_cooking_recipe_does_not_replace_previous_snapshot() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [{
                    "name": "minecraft:iron_from_iron_ore",
                    "type": "minecraft:smelting",
                    "data": { "ingredient": [stack(42)] }
                }]
            }))
            .unwrap();

        assert!(
            recipes
                .apply_declare_recipes(&json!({
                    "recipes": [{
                        "name": "minecraft:broken",
                        "type": "minecraft:smelting",
                        "data": {}
                    }]
                }))
                .is_err()
        );
        assert!(recipes.is_smeltable(CookingKind::Smelting, 42));
    }

    #[test]
    fn fuel_classification_waits_for_all_required_vanilla_item_tags() {
        let mut recipes = RecipeRuntime::new();
        assert_eq!(recipes.is_fuel(803), None);

        let mut registries = RegistryStore::new();
        registries
            .apply_tags(&full_fuel_tags())
            .expect("apply complete item-tag fixture");
        assert!(recipes.refresh_fuel_items(&registries));
        assert_eq!(recipes.is_fuel(1000), Some(true));
        assert_eq!(recipes.is_fuel(1001), Some(false));
        assert_eq!(recipes.is_fuel(803), Some(true));
        assert_eq!(recipes.is_fuel(9999), Some(false));
    }

    #[test]
    fn vanilla_direct_fuel_names_resolve_through_pinned_item_catalog() {
        assert_eq!(vanilla_item_id("coal"), Some(803));
        assert_eq!(vanilla_item_id("lava_bucket"), Some(910));
        assert_eq!(vanilla_item_id("dried_kelp_block"), Some(923));
        assert_eq!(vanilla_item_id("bucket"), Some(908));
    }

    #[test]
    fn vanilla_direct_fuel_manifest_resolves_all_names_to_unique_item_ids() {
        let ids = super::VANILLA_DIRECT_FUELS
            .iter()
            .map(|name| vanilla_item_id(name).unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), super::VANILLA_DIRECT_FUELS.len());
    }

    #[test]
    fn missing_required_fuel_tag_never_claims_fuel_set_is_complete() {
        let mut registries = RegistryStore::new();
        registries
            .apply_tags(&json!({
                "tags": [{
                    "tagType": "minecraft:item",
                    "tags": [{
                        "tagName": "minecraft:non_flammable_wood",
                        "entries": []
                    }]
                }]
            }))
            .unwrap();
        let mut recipes = RecipeRuntime::new();
        assert!(!recipes.refresh_fuel_items(&registries));
        assert_eq!(recipes.is_fuel(803), None);
    }
}

#[cfg(test)]
mod placement_grid_tests {
    use serde_json::json;

    use super::RecipeRuntime;

    fn stack(item_id: i32) -> serde_json::Value {
        json!({ "itemCount": 1, "itemId": item_id })
    }

    #[test]
    fn crafting_placement_grid_maps_shaped_and_shapeless_recipes() {
        let mut recipes = RecipeRuntime::new();
        recipes
            .apply_declare_recipes(&json!({
                "recipes": [
                    {
                        "name": "minecraft:test_shaped_placement",
                        "type": "minecraft:crafting_shaped",
                        "data": {
                            "group": "",
                            "category": 0,
                            "gridWidth": 2,
                            "gridHeight": 2,
                            "ingredients": [
                                [[stack(50)], [stack(51)]],
                                [[stack(52)], [stack(53)]]
                            ],
                            "result": stack(54),
                            "showNotification": false
                        }
                    },
                    {
                        "name": "minecraft:test_shapeless_placement",
                        "type": "minecraft:crafting_shapeless",
                        "data": {
                            "group": "",
                            "category": 0,
                            "ingredients": [[stack(61), stack(60)], [stack(62)]],
                            "result": stack(63)
                        }
                    }
                ]
            }))
            .unwrap();

        let shaped = &recipes.crafting_recipes()[0];
        assert_eq!(
            shaped.placement_grid(),
            vec![
                vec![50],
                vec![51],
                vec![],
                vec![52],
                vec![53],
                vec![],
                vec![],
                vec![],
                vec![]
            ]
        );

        let shapeless = &recipes.crafting_recipes()[1];
        assert_eq!(
            shapeless.placement_grid(),
            vec![
                vec![60, 61],
                vec![62],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                vec![]
            ]
        );
    }
}
