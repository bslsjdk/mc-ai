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
    player::inventory::{InventoryError, ItemStack},
    world::registry::RegistryStore,
};

static VANILLA_ITEM_IDS_BY_NAME: OnceLock<HashMap<String, i32>> = OnceLock::new();

fn vanilla_item_id(name: &str) -> Option<i32> {
    let item_ids = VANILLA_ITEM_IDS_BY_NAME.get_or_init(|| {
        let items: Value =
            serde_json::from_str(include_str!("../../mcagent/data/pc/1.21.1/items.json"))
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

#[derive(Debug, Error)]
pub enum RecipeRuntimeError {
    #[error("declare_recipes packet is missing a valid recipes array")]
    InvalidRecipes,
    #[error("cooking recipe {recipe} is missing a valid ingredient list")]
    InvalidIngredient { recipe: String },
    #[error(transparent)]
    Stack(#[from] InventoryError),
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
        let mut cooking_recipe_count = 0;

        for recipe in recipes {
            let Some(recipe_type) = recipe.get("type").and_then(Value::as_str) else {
                continue;
            };
            let Some(kind) = CookingKind::from_recipe_type(recipe_type) else {
                continue;
            };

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
        }

        self.smelting_inputs = smelting;
        self.blasting_inputs = blasting;
        self.smoking_inputs = smoking;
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
            .filter_map(|name| vanilla_item_id(name))
            .collect::<HashSet<_>>();

        let Some(non_flammable_wood) =
            registries.tag("minecraft:item", NON_FLAMMABLE_WOOD_TAG)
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

    pub fn fuel_tags_ready(&self) -> bool {
        self.fuel_tags_ready
    }

    pub fn is_smeltable(&self, kind: CookingKind, item_id: i32) -> bool {
        match kind {
            CookingKind::Smelting => self.smelting_inputs.contains(&item_id),
            CookingKind::Blasting => self.blasting_inputs.contains(&item_id),
            CookingKind::Smoking => self.smoking_inputs.contains(&item_id),
        }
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

    use super::{CookingKind, RecipeRuntime, vanilla_item_id};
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
                        "data": {}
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
