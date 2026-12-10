//! Vanilla 1.21.1 block-breaking speed calculation.
//!
//! The inputs are deliberately explicit. The world model currently knows block
//! state IDs but does not yet provide every block's hardness or every item
//! component rule, so callers must not silently substitute guesses for unknown
//! values. A later adapter can construct this context from synchronized player,
//! inventory, effect, attribute, and block metadata.

use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use serde_json::Value;
use thiserror::Error;

use super::{inventory::ItemStack, state::PlayerState};
use crate::world::registry::RegistryStore;

/// Inputs to AbstractBlock::calcBlockBreakingDelta and
/// PlayerEntity::getBlockBreakingSpeed for one block-breaking tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MiningBreakContext {
    /// BlockState.getHardness(world, pos). -1.0 is the unbreakable sentinel.
    pub hardness: f32,
    /// ItemStack.getMiningSpeedMultiplier(block).
    pub tool_speed: f32,
    /// BlockState.isToolRequired().
    pub requires_tool: bool,
    /// ItemStack.isSuitableFor(block), via ToolComponent.correct_for_drops.
    pub correct_tool: bool,
    /// PLAYER_MINING_EFFICIENCY attribute value.
    pub mining_efficiency: f32,
    /// Zero-based Haste amplifier, if active.
    pub haste_amplifier: Option<u8>,
    /// Zero-based Mining Fatigue amplifier, if active.
    pub fatigue_amplifier: Option<u8>,
    /// PLAYER_BLOCK_BREAK_SPEED attribute value.
    pub block_break_speed: f32,
    /// Whether the player is submerged in water.
    pub submerged: bool,
    /// PLAYER_SUBMERGED_MINING_SPEED attribute value.
    pub submerged_mining_speed: f32,
    /// PlayerEntity.isOnGround().
    pub on_ground: bool,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum MiningBreakError {
    #[error("invalid mining input: {0}")]
    InvalidInput(&'static str),
}

impl MiningBreakContext {
    /// Calculate the per-tick block-breaking delta using the vanilla 1.21.1
    /// operation order. Positive infinity is preserved: hardness 0 produces an
    /// infinite delta in vanilla and therefore takes the immediate-break path.
    pub fn calculate_delta(self) -> Result<f32, MiningBreakError> {
        if self.hardness == -1.0 {
            return Ok(0.0);
        }
        if !self.hardness.is_finite() || self.hardness < 0.0 {
            return Err(MiningBreakError::InvalidInput("block hardness"));
        }
        validate_non_negative(self.tool_speed, "tool mining speed")?;
        validate_non_negative(self.block_break_speed, "block break speed attribute")?;

        let mut speed = self.tool_speed;
        if speed > 1.0 {
            validate_non_negative(self.mining_efficiency, "mining efficiency")?;
            speed += self.mining_efficiency;
        }

        if let Some(amplifier) = self.haste_amplifier {
            speed *= 1.0 + (f32::from(amplifier) + 1.0) * 0.2;
        }

        if let Some(amplifier) = self.fatigue_amplifier {
            speed *= match amplifier {
                0 => 0.3,
                1 => 0.09,
                2 => 0.0027,
                _ => 8.1e-4,
            };
        }

        speed *= self.block_break_speed;
        if self.submerged {
            validate_non_negative(
                self.submerged_mining_speed,
                "submerged mining speed attribute",
            )?;
            speed *= self.submerged_mining_speed;
        }
        if !self.on_ground {
            speed /= 5.0;
        }

        let divisor = if !self.requires_tool || self.correct_tool {
            30.0
        } else {
            100.0
        };

        // Preserve IEEE-754 results for hardness == 0: speed > 0 yields +inf,
        // while speed == 0 yields NaN, matching the vanilla float expression.
        Ok(speed / self.hardness / divisor)
    }
}

/// Errors while resolving a break context from synchronized 1.21.1 data.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum MiningAdapterError {
    #[error("unknown Vanilla 1.21.1 block state id {0}")]
    UnknownBlockState(i32),
    #[error("item registry has no entry for item id {0}")]
    MissingItemRegistryEntry(i32),
    #[error("block registry has no entry for {0}")]
    MissingBlockRegistryEntry(String),
    #[error(
        "item has no known Vanilla default ToolComponent and no explicit component was supplied"
    )]
    UnknownDefaultToolComponent,
    #[error("invalid tool component field {0}")]
    InvalidToolComponent(&'static str),
    #[error("block tag {0} is not present in the synchronized block tag registry")]
    UnknownBlockTag(String),
    #[error("attribute {0} is not present in the synchronized registry")]
    MissingAttribute(&'static str),
    #[error("player attribute {0} has not been synchronized")]
    MissingPlayerAttribute(&'static str),
    #[error("invalid player attribute value for {0}")]
    InvalidPlayerAttribute(&'static str),
    #[error("effect {0} is not present in the synchronized registry")]
    MissingEffect(&'static str),
    #[error("effect amplifier for {0} is outside the supported protocol range")]
    InvalidEffectAmplifier(&'static str),
}

/// A ToolComponent block selector. Packet-encoded ID lists are already expanded
/// by the server, while tag selectors are retained when supplied by a decoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MiningBlockSet {
    Ids(Vec<i32>),
    Tag(String),
}

impl MiningBlockSet {
    fn from_wire(value: &Value) -> Result<Self, MiningAdapterError> {
        if let Some(name) = value
            .as_str()
            .or_else(|| value.get("name").and_then(Value::as_str))
            .or_else(|| value.get("tag").and_then(Value::as_str))
            .or_else(|| value.get("tagName").and_then(Value::as_str))
        {
            return Ok(Self::Tag(name.to_owned()));
        }

        if let Some(single) = value.get("single").and_then(Value::as_i64) {
            return i32::try_from(single)
                .map(|id| Self::Ids(vec![id]))
                .map_err(|_| MiningAdapterError::InvalidToolComponent("rules[].blocks.single"));
        }

        let ids = value
            .get("values")
            .or_else(|| value.get("ids"))
            .or_else(|| value.as_array().map(|_| value))
            .and_then(Value::as_array)
            .ok_or(MiningAdapterError::InvalidToolComponent("rules[].blocks"))?;

        let ids = ids
            .iter()
            .map(|id| {
                id.as_i64()
                    .and_then(|id| i32::try_from(id).ok())
                    .ok_or(MiningAdapterError::InvalidToolComponent("rules[].blocks[]"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::Ids(ids))
    }

    fn matches(
        &self,
        block_id: i32,
        registries: &RegistryStore,
    ) -> Result<bool, MiningAdapterError> {
        match self {
            Self::Ids(ids) => Ok(ids.contains(&block_id)),
            Self::Tag(name) => registries
                .tag("minecraft:block", name)
                .map(|entries| entries.contains(&block_id))
                .ok_or_else(|| MiningAdapterError::UnknownBlockTag(name.clone())),
        }
    }
}

/// One ordered vanilla ToolComponent rule. Speed and drop suitability are
/// independent optional fields and therefore have independent first-match scans.
#[derive(Clone, Debug, PartialEq)]
pub struct MiningToolRule {
    pub blocks: MiningBlockSet,
    pub speed: Option<f32>,
    pub correct_for_drops: Option<bool>,
}

/// Explicit ToolComponent data from an ItemStack component delta.
///
/// This intentionally does not invent an item's default component set. Vanilla
/// item defaults are not carried in the network component delta; until that
/// catalogue is materialized, a non-empty stack without an explicit tool
/// component is reported as unknown rather than treated as a hand or a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct MiningToolComponent {
    pub rules: Vec<MiningToolRule>,
    pub default_mining_speed: f32,
    pub damage_per_block: i32,
}

impl MiningToolComponent {
    fn hand() -> Self {
        Self {
            rules: Vec::new(),
            default_mining_speed: 1.0,
            damage_per_block: 1,
        }
    }

    pub fn from_item_stack(stack: &ItemStack) -> Result<Self, MiningAdapterError> {
        if stack.is_empty()
            || stack.removed_components.contains("tool")
            || stack.removed_components.contains("minecraft:tool")
        {
            return Ok(Self::hand());
        }

        let value = stack
            .added_components
            .get("tool")
            .or_else(|| stack.added_components.get("minecraft:tool"))
            .ok_or(MiningAdapterError::UnknownDefaultToolComponent)?;

        let default_mining_speed = value
            .get("defaultMiningSpeed")
            .or_else(|| value.get("default_mining_speed"))
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .filter(|value| value.is_finite() && *value > 0.0)
            .ok_or(MiningAdapterError::InvalidToolComponent(
                "defaultMiningSpeed",
            ))?;

        let damage_per_block = value
            .get("damagePerBlock")
            .or_else(|| value.get("damage_per_block"))
            .and_then(Value::as_i64)
            .and_then(|value| i32::try_from(value).ok())
            .filter(|value| *value >= 0)
            .ok_or(MiningAdapterError::InvalidToolComponent("damagePerBlock"))?;

        let wire_rules = value
            .get("rules")
            .and_then(Value::as_array)
            .ok_or(MiningAdapterError::InvalidToolComponent("rules"))?;
        let mut rules = Vec::with_capacity(wire_rules.len());
        for rule in wire_rules {
            let blocks = MiningBlockSet::from_wire(
                rule.get("blocks")
                    .ok_or(MiningAdapterError::InvalidToolComponent("rules[].blocks"))?,
            )?;
            let speed = optional_positive_f32(rule.get("speed"), "rules[].speed")?;
            let correct_for_drops = rule
                .get("correctDropForBlocks")
                .or_else(|| rule.get("correct_for_drops"))
                .or_else(|| rule.get("correctForDrops"))
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_bool()
                        .ok_or(MiningAdapterError::InvalidToolComponent(
                            "rules[].correctDropForBlocks",
                        ))
                })
                .transpose()?;
            rules.push(MiningToolRule {
                blocks,
                speed,
                correct_for_drops,
            });
        }

        Ok(Self {
            rules,
            default_mining_speed,
            damage_per_block,
        })
    }

    /// Resolve an item stack using its explicit component delta first, then
    /// the pinned Vanilla 1.21.1 item defaults. Unknown modded item defaults
    /// fail closed instead of silently becoming hand tools.
    pub fn from_item_stack_with_registry(
        stack: &ItemStack,
        registries: &RegistryStore,
    ) -> Result<Self, MiningAdapterError> {
        if stack.is_empty()
            || stack.removed_components.contains("tool")
            || stack.removed_components.contains("minecraft:tool")
        {
            return Ok(Self::hand());
        }

        if stack.added_components.contains_key("tool")
            || stack.added_components.contains_key("minecraft:tool")
        {
            return Self::from_item_stack(stack);
        }

        let item_name = vanilla_item_name(stack.item_id)
            .ok_or(MiningAdapterError::MissingItemRegistryEntry(stack.item_id))?;
        vanilla_default_tool_component(item_name, registries)
    }

    /// Matches ToolComponent.getSpeed: first matching rule that declares a
    /// speed wins; otherwise use defaultMiningSpeed.
    pub fn mining_speed(
        &self,
        block_id: i32,
        registries: &RegistryStore,
    ) -> Result<f32, MiningAdapterError> {
        for rule in &self.rules {
            if let Some(speed) = rule.speed
                && rule.blocks.matches(block_id, registries)?
            {
                return Ok(speed);
            }
        }
        Ok(self.default_mining_speed)
    }

    /// Matches ToolComponent.isCorrectForDrops independently of the speed scan.
    /// A matching rule with no correctDropForBlocks value does not terminate it.
    pub fn is_correct_for_drops(
        &self,
        block_id: i32,
        registries: &RegistryStore,
    ) -> Result<bool, MiningAdapterError> {
        for rule in &self.rules {
            if let Some(correct) = rule.correct_for_drops
                && rule.blocks.matches(block_id, registries)?
            {
                return Ok(correct);
            }
        }
        Ok(false)
    }
}

fn registry_block_id(_registries: &RegistryStore, name: &str) -> Result<i32, MiningAdapterError> {
    vanilla_block_mining_ranges()
        .iter()
        .find(|range| format!("minecraft:{}", range.block_name) == name)
        .map(|range| range.block_id)
        .ok_or_else(|| MiningAdapterError::MissingBlockRegistryEntry(name.to_owned()))
}

fn vanilla_item_name(item_id: i32) -> Option<&'static str> {
    static ITEMS_BY_ID: OnceLock<HashMap<i32, String>> = OnceLock::new();
    ITEMS_BY_ID
        .get_or_init(|| {
            let items: Value =
                serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/items.json"))
                    .expect("pinned Minecraft 1.21.1 item catalogue must be valid JSON");
            items
                .as_array()
                .expect("pinned Minecraft 1.21.1 item catalogue must be an array")
                .iter()
                .filter_map(|item| {
                    let id = i32::try_from(item.get("id")?.as_i64()?).ok()?;
                    let name = item.get("name")?.as_str()?.to_owned();
                    Some((id, name))
                })
                .collect()
        })
        .get(&item_id)
        .map(String::as_str)
}

fn vanilla_attribute_definition(name: &str) -> Option<(i32, f32)> {
    static ATTRIBUTES: OnceLock<HashMap<String, (i32, f32)>> = OnceLock::new();
    ATTRIBUTES
        .get_or_init(|| {
            let attributes: Value = serde_json::from_str(include_str!(
                "../../../mcagent/data/pc/1.21.1/attributes.json"
            ))
            .expect("pinned Minecraft 1.21.1 attribute catalogue must be valid JSON");
            attributes
                .as_array()
                .expect("pinned Minecraft 1.21.1 attribute catalogue must be an array")
                .iter()
                .enumerate()
                .filter_map(|(id, attribute)| {
                    let id = i32::try_from(id).ok()?;
                    let resource = attribute.get("resource")?.as_str()?.to_owned();
                    let default = attribute
                        .get("default")?
                        .as_f64()
                        .map(|value| value as f32)
                        .filter(|value| value.is_finite())?;
                    Some((resource, (id, default)))
                })
                .collect()
        })
        .get(name)
        .copied()
}

fn vanilla_attribute_registry_id(name: &str) -> Option<i32> {
    vanilla_attribute_definition(name).map(|(id, _)| id)
}

fn vanilla_mob_effect_registry_id(name: &str) -> Option<i32> {
    match name {
        "minecraft:haste" => Some(2),
        "minecraft:mining_fatigue" => Some(3),
        _ => None,
    }
}

fn vanilla_default_tool_component(
    item_name: &str,
    registries: &RegistryStore,
) -> Result<MiningToolComponent, MiningAdapterError> {
    if item_name == "mace" || item_name == "trident" {
        return Ok(MiningToolComponent {
            rules: Vec::new(),
            default_mining_speed: 1.0,
            damage_per_block: 2,
        });
    }

    if item_name == "shears" {
        let cobweb = registry_block_id(registries, "minecraft:cobweb")?;
        let vine = registry_block_id(registries, "minecraft:vine")?;
        let glow_lichen = registry_block_id(registries, "minecraft:glow_lichen")?;
        return Ok(MiningToolComponent {
            rules: vec![
                MiningToolRule {
                    blocks: MiningBlockSet::Ids(vec![cobweb]),
                    speed: Some(15.0),
                    correct_for_drops: Some(true),
                },
                MiningToolRule {
                    blocks: MiningBlockSet::Tag("minecraft:leaves".to_owned()),
                    speed: Some(15.0),
                    correct_for_drops: None,
                },
                MiningToolRule {
                    blocks: MiningBlockSet::Tag("minecraft:wool".to_owned()),
                    speed: Some(5.0),
                    correct_for_drops: None,
                },
                MiningToolRule {
                    blocks: MiningBlockSet::Ids(vec![vine, glow_lichen]),
                    speed: Some(2.0),
                    correct_for_drops: None,
                },
            ],
            default_mining_speed: 1.0,
            damage_per_block: 1,
        });
    }

    if item_name.ends_with("_sword") {
        let cobweb = registry_block_id(registries, "minecraft:cobweb")?;
        return Ok(MiningToolComponent {
            rules: vec![
                MiningToolRule {
                    blocks: MiningBlockSet::Ids(vec![cobweb]),
                    speed: Some(15.0),
                    correct_for_drops: Some(true),
                },
                MiningToolRule {
                    blocks: MiningBlockSet::Tag("minecraft:sword_efficient".to_owned()),
                    speed: Some(1.5),
                    correct_for_drops: None,
                },
            ],
            default_mining_speed: 1.0,
            damage_per_block: 2,
        });
    }

    if let Some((material, tool_type)) = item_name.rsplit_once('_') {
        let (inverse_material, mining_speed) = match material {
            "wooden" => ("wooden", 2.0),
            "stone" => ("stone", 4.0),
            "iron" => ("iron", 6.0),
            "diamond" => ("diamond", 8.0),
            "golden" => ("gold", 12.0),
            "netherite" => ("netherite", 9.0),
            _ => ("", 0.0),
        };
        if !inverse_material.is_empty() && matches!(tool_type, "pickaxe" | "axe" | "shovel" | "hoe")
        {
            return Ok(MiningToolComponent {
                rules: vec![
                    MiningToolRule {
                        blocks: MiningBlockSet::Tag(format!(
                            "minecraft:incorrect_for_{inverse_material}_tool"
                        )),
                        speed: None,
                        correct_for_drops: Some(false),
                    },
                    MiningToolRule {
                        blocks: MiningBlockSet::Tag(format!("minecraft:mineable/{tool_type}")),
                        speed: Some(mining_speed),
                        correct_for_drops: Some(true),
                    },
                ],
                default_mining_speed: 1.0,
                damage_per_block: 1,
            });
        }
    }

    // The pinned Vanilla Items registry has no ToolComponent defaults for
    // other item types. Modded namespaces are rejected before reaching here.
    Ok(MiningToolComponent::hand())
}

fn optional_positive_f32(
    value: Option<&Value>,
    field: &'static str,
) -> Result<Option<f32>, MiningAdapterError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let value = value
        .as_f64()
        .map(|value| value as f32)
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or(MiningAdapterError::InvalidToolComponent(field))?;
    Ok(Some(value))
}

#[derive(Clone, Debug)]
struct VanillaBlockMiningRange {
    block_name: String,
    block_id: i32,
    min_state: i32,
    max_state: i32,
    hardness: f32,
    requires_tool: bool,
}

fn vanilla_block_mining_ranges() -> &'static [VanillaBlockMiningRange] {
    static RANGES: OnceLock<Vec<VanillaBlockMiningRange>> = OnceLock::new();
    RANGES.get_or_init(|| {
        let blocks: Value =
            serde_json::from_str(include_str!("../../../mcagent/data/pc/1.21.1/blocks.json"))
                .expect("pinned Minecraft 1.21.1 block catalogue must be valid JSON");
        let required_metadata: Value = serde_json::from_str(include_str!(
            "../../../mcagent/data/pc/1.21.1/requires_tool_blocks.json"
        ))
        .expect("pinned Vanilla 1.21.1 requires-tool metadata must be valid JSON");
        let required_names = required_metadata
            .get("block_names")
            .and_then(Value::as_array)
            .expect("requires-tool metadata must contain block_names")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect::<HashSet<_>>();
        let expected_count = required_metadata
            .get("count")
            .and_then(Value::as_u64)
            .expect("requires-tool metadata must contain count")
            as usize;
        assert_eq!(required_names.len(), expected_count);

        let mut found_required = 0usize;
        let mut ranges = blocks
            .as_array()
            .expect("pinned Minecraft 1.21.1 block catalogue must be an array")
            .iter()
            .filter_map(|block| {
                let name = block.get("name")?.as_str()?;
                let block_id = i32::try_from(block.get("id")?.as_i64()?).ok()?;
                let min_state = i32::try_from(block.get("minStateId")?.as_i64()?).ok()?;
                let max_state = i32::try_from(block.get("maxStateId")?.as_i64()?).ok()?;
                let hardness = block.get("hardness")?.as_f64()? as f32;
                let requires_tool = required_names.contains(name);
                if requires_tool {
                    found_required += 1;
                }
                (min_state <= max_state && hardness.is_finite()).then_some(
                    VanillaBlockMiningRange {
                        block_name: name.to_owned(),
                        block_id,
                        min_state,
                        max_state,
                        hardness,
                        requires_tool,
                    },
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found_required, expected_count,
            "all requires-tool blocks need state ranges"
        );
        ranges.sort_unstable_by_key(|range| range.min_state);
        ranges
    })
}

/// Look up one Vanilla block by global BlockState ID. The returned range
/// keeps the Block registry key separate from the state-ID interval: a block
/// can own many states, and its registry ID is not interchangeable with any
/// of those state IDs.
fn vanilla_block_mining_range(state_id: i32) -> Option<&'static VanillaBlockMiningRange> {
    if state_id < 0 {
        return None;
    }
    let ranges = vanilla_block_mining_ranges();
    let index = ranges.partition_point(|range| range.max_state < state_id);
    ranges
        .get(index)
        .filter(|range| range.min_state <= state_id && state_id <= range.max_state)
}

/// Resolve the dynamic minecraft:block registry ID for a Vanilla block state.
///
/// ToolComponent ID selectors and synchronized block tags contain Block
/// registry IDs, whereas chunk palettes and hardness metadata use BlockState
/// IDs. Keep the namespaces separate and fail closed if the block registry
/// entry was not synchronized.
fn vanilla_block_registry_id(
    state_id: i32,
    _registries: &RegistryStore,
) -> Result<i32, MiningAdapterError> {
    vanilla_block_mining_range(state_id)
        .map(|range| range.block_id)
        .ok_or(MiningAdapterError::UnknownBlockState(state_id))
}

/// Resolve hardness from the pinned Vanilla 1.21.1 block-state catalogue.
///
/// Modded/unknown state IDs return None; callers must not substitute guessed
/// hardness. The same pinned state-range table also carries exact
/// Block.Settings.requiresTool metadata extracted from the Vanilla 1.21.1
/// Blocks registry and its copy/copyShallow inheritance graph.
pub fn vanilla_block_hardness(state_id: i32) -> Option<f32> {
    vanilla_block_mining_range(state_id).map(|range| range.hardness)
}

/// Resolve Block.Settings.requiresTool for a Vanilla 1.21.1 block state.
/// Modded or unknown state IDs return None rather than being guessed.
pub fn vanilla_block_requires_tool(state_id: i32) -> Option<bool> {
    vanilla_block_mining_range(state_id).map(|range| range.requires_tool)
}

/// Whether a Vanilla 1.21.1 BlockState belongs to one of the three air blocks.
/// Unknown/modded state IDs are not assumed to be air.
pub fn vanilla_block_is_air(state_id: i32) -> Option<bool> {
    vanilla_block_mining_range(state_id)
        .map(|range| matches!(range.block_name.as_str(), "air" | "cave_air" | "void_air"))
}

/// Player-side mining modifiers decoded from authoritative attribute/effect packets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerMiningModifiers {
    pub mining_efficiency: f32,
    pub haste_amplifier: Option<u8>,
    pub fatigue_amplifier: Option<u8>,
    pub block_break_speed: f32,
    pub submerged_mining_speed: f32,
}

impl PlayerMiningModifiers {
    pub fn from_player(
        player: &PlayerState,
        registries: &RegistryStore,
    ) -> Result<Self, MiningAdapterError> {
        let mining_efficiency =
            player_attribute(player, registries, "minecraft:player.mining_efficiency")?;
        let block_break_speed =
            player_attribute(player, registries, "minecraft:player.block_break_speed")?;
        let submerged_mining_speed = player_attribute(
            player,
            registries,
            "minecraft:player.submerged_mining_speed",
        )?;
        let haste_amplifier = player_effect_amplifier(player, registries, "minecraft:haste")?;
        let fatigue_amplifier =
            player_effect_amplifier(player, registries, "minecraft:mining_fatigue")?;

        Ok(Self {
            mining_efficiency,
            haste_amplifier,
            fatigue_amplifier,
            block_break_speed,
            submerged_mining_speed,
        })
    }
}

fn player_attribute(
    player: &PlayerState,
    _registries: &RegistryStore,
    name: &'static str,
) -> Result<f32, MiningAdapterError> {
    let (id, default) =
        vanilla_attribute_definition(name).ok_or(MiningAdapterError::MissingAttribute(name))?;
    // Vanilla's built-in attribute instance starts at its catalogue default.
    // The server may omit unchanged default-valued attributes from updates, so
    // absence from PlayerState is not the same as an unknown attribute.
    let value = player
        .attributes()
        .get(&id)
        .map_or(default, |attribute| attribute.value() as f32);
    if !value.is_finite() || value < 0.0 {
        return Err(MiningAdapterError::InvalidPlayerAttribute(name));
    }
    Ok(value)
}

fn player_effect_amplifier(
    player: &PlayerState,
    _registries: &RegistryStore,
    name: &'static str,
) -> Result<Option<u8>, MiningAdapterError> {
    let id = vanilla_mob_effect_registry_id(name).ok_or(MiningAdapterError::MissingEffect(name))?;
    player
        .effects()
        .get(&id)
        .map(|effect| {
            u8::try_from(effect.amplifier)
                .map_err(|_| MiningAdapterError::InvalidEffectAmplifier(name))
        })
        .transpose()
}

/// Build a mining formula context from the best-known synchronized inputs.
///
/// The caller supplies requires_tool, submersion and grounded state because
/// those are not yet part of the current block/player snapshot. Unknown block
/// states and unresolved default item components fail closed.
pub fn build_mining_break_context(
    block_state_id: i32,
    requires_tool: bool,
    held_stack: &ItemStack,
    player: &PlayerState,
    registries: &RegistryStore,
    submerged: bool,
    on_ground: bool,
) -> Result<MiningBreakContext, MiningAdapterError> {
    let hardness = vanilla_block_hardness(block_state_id)
        .ok_or(MiningAdapterError::UnknownBlockState(block_state_id))?;
    let block_registry_id = vanilla_block_registry_id(block_state_id, registries)?;
    let tool = MiningToolComponent::from_item_stack_with_registry(held_stack, registries)?;
    let tool_speed = tool.mining_speed(block_registry_id, registries)?;
    let correct_tool = tool.is_correct_for_drops(block_registry_id, registries)?;
    let modifiers = PlayerMiningModifiers::from_player(player, registries)?;

    Ok(MiningBreakContext {
        hardness,
        tool_speed,
        requires_tool,
        correct_tool,
        mining_efficiency: modifiers.mining_efficiency,
        haste_amplifier: modifiers.haste_amplifier,
        fatigue_amplifier: modifiers.fatigue_amplifier,
        block_break_speed: modifiers.block_break_speed,
        submerged,
        submerged_mining_speed: modifiers.submerged_mining_speed,
        on_ground,
    })
}

/// Build a complete Vanilla context, including the exact tool-required flag
/// derived from Block.Settings.requiresTool in the pinned 1.21.1 source data.
pub fn build_vanilla_mining_break_context(
    block_state_id: i32,
    held_stack: &ItemStack,
    player: &PlayerState,
    registries: &RegistryStore,
    submerged: bool,
    on_ground: bool,
) -> Result<MiningBreakContext, MiningAdapterError> {
    let requires_tool = vanilla_block_requires_tool(block_state_id)
        .ok_or(MiningAdapterError::UnknownBlockState(block_state_id))?;
    build_mining_break_context(
        block_state_id,
        requires_tool,
        held_stack,
        player,
        registries,
        submerged,
        on_ground,
    )
}

fn validate_non_negative(value: f32, field: &'static str) -> Result<(), MiningBreakError> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(MiningBreakError::InvalidInput(field))
    }
}

#[cfg(test)]
mod tests {
    use super::{MiningBreakContext, MiningBreakError};

    fn context() -> MiningBreakContext {
        MiningBreakContext {
            hardness: 1.5,
            tool_speed: 1.0,
            requires_tool: true,
            correct_tool: false,
            mining_efficiency: 0.0,
            haste_amplifier: None,
            fatigue_amplifier: None,
            block_break_speed: 1.0,
            submerged: false,
            submerged_mining_speed: 0.2,
            on_ground: true,
        }
    }

    #[test]
    fn vanilla_block_state_hardness_uses_state_ranges_and_rejects_unknown_ids() {
        assert_eq!(super::vanilla_block_hardness(1), Some(1.5));
        assert_eq!(super::vanilla_block_hardness(79), Some(-1.0));
        assert_eq!(super::vanilla_block_hardness(26_684), None);
        assert_eq!(super::vanilla_block_hardness(-1), None);
    }

    #[test]
    fn tool_component_uses_independent_first_matching_rule_scans() {
        use super::MiningToolComponent;
        use crate::world::registry::RegistryStore;
        use serde_json::json;

        let mut stack = super::ItemStack::new(1, 1, 64);
        stack.added_components.insert(
            "tool".to_owned(),
            json!({
                "rules": [
                    {
                        "blocks": { "values": [1, 2] },
                        "speed": 6.0,
                        "correctDropForBlocks": null
                    },
                    {
                        "blocks": { "single": 1 },
                        "speed": 3.0,
                        "correctDropForBlocks": false
                    },
                    {
                        "blocks": { "single": 1 },
                        "speed": 9.0,
                        "correctDropForBlocks": true
                    }
                ],
                "defaultMiningSpeed": 1.0,
                "damagePerBlock": 1
            }),
        );
        let registries = RegistryStore::new();
        let tool = MiningToolComponent::from_item_stack(&stack).unwrap();

        assert_eq!(tool.mining_speed(1, &registries).unwrap(), 6.0);
        assert!(!tool.is_correct_for_drops(1, &registries).unwrap());
        assert_eq!(tool.mining_speed(3, &registries).unwrap(), 1.0);
    }

    #[test]
    fn tool_component_tag_rules_use_synchronized_block_tags() {
        use super::MiningToolComponent;
        use crate::world::registry::RegistryStore;
        use serde_json::json;

        let mut registries = RegistryStore::new();
        registries
            .apply_tags(&json!({
                "tags": [{
                    "tagType": "minecraft:block",
                    "tags": [{
                        "tagName": "minecraft:mineable/pickaxe",
                        "entries": [1, 2]
                    }]
                }]
            }))
            .unwrap();

        let mut stack = super::ItemStack::new(1, 1, 64);
        stack.added_components.insert(
            "minecraft:tool".to_owned(),
            json!({
                "rules": [{
                    "blocks": { "name": "minecraft:mineable/pickaxe" },
                    "speed": 5.0,
                    "correctDropForBlocks": true
                }],
                "defaultMiningSpeed": 1.0,
                "damagePerBlock": 1
            }),
        );
        let tool = MiningToolComponent::from_item_stack(&stack).unwrap();
        assert_eq!(tool.mining_speed(2, &registries).unwrap(), 5.0);
        assert!(tool.is_correct_for_drops(2, &registries).unwrap());
        assert_eq!(tool.mining_speed(3, &registries).unwrap(), 1.0);
        assert!(matches!(
            tool.mining_speed(3, &RegistryStore::new()),
            Err(super::MiningAdapterError::UnknownBlockTag(_))
        ));
    }

    #[test]
    fn non_empty_stack_without_explicit_tool_component_is_not_guessed() {
        let stack = super::ItemStack::new(1, 1, 64);
        assert_eq!(
            super::MiningToolComponent::from_item_stack(&stack),
            Err(super::MiningAdapterError::UnknownDefaultToolComponent)
        );
    }

    #[test]
    fn absent_mining_attributes_use_vanilla_defaults_and_synced_values_override_them() {
        use crate::entity::{AttributeState, AttributeUpdate};
        use crate::world::registry::RegistryStore;
        use serde_json::json;

        let registries = RegistryStore::new();
        let mut player = super::PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));

        let defaults = super::PlayerMiningModifiers::from_player(&player, &registries).unwrap();
        assert_eq!(defaults.mining_efficiency, 0.0);
        assert_eq!(defaults.block_break_speed, 1.0);
        assert_eq!(defaults.submerged_mining_speed, 0.2);
        assert_eq!(defaults.haste_amplifier, None);
        assert_eq!(defaults.fatigue_amplifier, None);

        player.apply_attribute_updates(vec![
            AttributeUpdate {
                attribute_id: 19,
                state: AttributeState {
                    base: 3.0,
                    modifiers: Vec::new(),
                },
            },
            AttributeUpdate {
                attribute_id: 5,
                state: AttributeState {
                    base: 1.5,
                    modifiers: Vec::new(),
                },
            },
            AttributeUpdate {
                attribute_id: 28,
                state: AttributeState {
                    base: 0.5,
                    modifiers: Vec::new(),
                },
            },
        ]);
        let synchronized =
            super::PlayerMiningModifiers::from_player(&player, &registries).unwrap();
        assert_eq!(synchronized.mining_efficiency, 3.0);
        assert_eq!(synchronized.block_break_speed, 1.5);
        assert_eq!(synchronized.submerged_mining_speed, 0.5);
    }

    #[test]
    fn authoritative_adapter_combines_block_tool_attributes_and_effects() {
        use crate::entity::{AttributeState, AttributeUpdate};
        use crate::world::registry::RegistryStore;
        use serde_json::json;

        let registries = RegistryStore::new();

        let mut player = super::PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));
        player.apply_attribute_updates(vec![
            AttributeUpdate {
                attribute_id: 19,
                state: AttributeState {
                    base: 0.0,
                    modifiers: Vec::new(),
                },
            },
            AttributeUpdate {
                attribute_id: 5,
                state: AttributeState {
                    base: 1.0,
                    modifiers: Vec::new(),
                },
            },
            AttributeUpdate {
                attribute_id: 28,
                state: AttributeState {
                    base: 0.2,
                    modifiers: Vec::new(),
                },
            },
        ]);
        player
            .apply_entity_effect(&json!({
                "entityId": 42,
                "effectId": 2,
                "amplifier": 1,
                "duration": 200,
                "flags": 0
            }))
            .unwrap();

        let context = super::build_vanilla_mining_break_context(
            1,
            &super::ItemStack::empty(),
            &player,
            &registries,
            false,
            true,
        )
        .unwrap();
        assert_eq!(context.hardness, 1.5);
        assert_eq!(context.tool_speed, 1.0);
        assert_eq!(context.haste_amplifier, Some(1));
        assert_eq!(context.fatigue_amplifier, None);
        assert_eq!(
            super::vanilla_attribute_registry_id("minecraft:player.block_break_speed"),
            Some(5)
        );
        assert_eq!(
            super::vanilla_attribute_registry_id("minecraft:player.mining_efficiency"),
            Some(19)
        );
        assert_eq!(
            super::vanilla_attribute_registry_id("minecraft:player.submerged_mining_speed"),
            Some(28)
        );
        assert_eq!(
            super::vanilla_mob_effect_registry_id("minecraft:haste"),
            Some(2)
        );
        assert_eq!(
            super::vanilla_mob_effect_registry_id("minecraft:mining_fatigue"),
            Some(3)
        );
        assert!((context.calculate_delta().unwrap() - (1.4 / 1.5 / 100.0)).abs() < 1.0e-7);
    }

    fn synthetic_tool_registry() -> crate::world::registry::RegistryStore {
        use crate::world::registry::RegistryStore;
        use serde_json::json;

        let mut registries = RegistryStore::new();
        // Block and Item are static protocol-767 registries; only tag membership
        // arrives from the server during Configuration.
        registries
            .apply_tags(&json!({
                "tags": [{
                    "tagType": "minecraft:block",
                    "tags": [
                        {
                            "tagName": "minecraft:incorrect_for_diamond_tool",
                            "entries": [82]
                        },
                        {
                            "tagName": "minecraft:mineable/pickaxe",
                            "entries": [1]
                        },
                        {
                            "tagName": "minecraft:sword_efficient",
                            "entries": [1]
                        },
                        {
                            "tagName": "minecraft:leaves",
                            "entries": [82]
                        },
                        {
                            "tagName": "minecraft:wool",
                            "entries": [35]
                        }
                    ]
                }]
            }))
            .unwrap();
        registries
    }

    #[test]
    fn vanilla_block_state_ids_are_resolved_before_tool_registry_rules() {
        use super::{MiningToolComponent, vanilla_block_registry_id};

        let registries = synthetic_tool_registry();
        // In pinned 1.21.1 data oak_leaves owns state IDs 237..=264 and
        // static Block registry ID 82; no dynamic registry_data is required.
        let block_registry_id = vanilla_block_registry_id(237, &registries).unwrap();
        assert_eq!(block_registry_id, 82);
        assert_ne!(block_registry_id, 237);

        let shears = MiningToolComponent::from_item_stack_with_registry(
            &super::ItemStack::new(983, 1, 1),
            &registries,
        )
        .unwrap();
        assert_eq!(
            shears.mining_speed(block_registry_id, &registries).unwrap(),
            15.0
        );
        assert_eq!(shears.mining_speed(237, &registries).unwrap(), 1.0);
    }

    #[test]
    fn vanilla_tool_material_defaults_match_1_21_1_tool_materials() {
        use super::ItemStack;
        use super::MiningToolComponent;

        let registries = synthetic_tool_registry();
        let pickaxe = ItemStack::new(840, 1, 1);
        let tool =
            MiningToolComponent::from_item_stack_with_registry(&pickaxe, &registries).unwrap();

        assert_eq!(tool.default_mining_speed, 1.0);
        assert_eq!(tool.damage_per_block, 1);
        assert_eq!(tool.mining_speed(1, &registries).unwrap(), 8.0);
        assert!(tool.is_correct_for_drops(1, &registries).unwrap());
        assert_eq!(tool.mining_speed(82, &registries).unwrap(), 1.0);
        assert!(!tool.is_correct_for_drops(82, &registries).unwrap());
    }

    #[test]
    fn vanilla_sword_and_shears_defaults_match_their_ordered_rules() {
        use super::ItemStack;
        use super::MiningToolComponent;

        let registries = synthetic_tool_registry();
        let sword = MiningToolComponent::from_item_stack_with_registry(
            &ItemStack::new(818, 1, 1),
            &registries,
        )
        .unwrap();
        assert_eq!(sword.mining_speed(122, &registries).unwrap(), 15.0);
        assert!(sword.is_correct_for_drops(122, &registries).unwrap());
        assert_eq!(sword.mining_speed(1, &registries).unwrap(), 1.5);
        assert!(!sword.is_correct_for_drops(1, &registries).unwrap());
        assert_eq!(sword.damage_per_block, 2);

        let shears = MiningToolComponent::from_item_stack_with_registry(
            &ItemStack::new(983, 1, 1),
            &registries,
        )
        .unwrap();
        assert_eq!(shears.mining_speed(122, &registries).unwrap(), 15.0);
        assert!(shears.is_correct_for_drops(122, &registries).unwrap());
        assert_eq!(shears.mining_speed(82, &registries).unwrap(), 15.0);
        assert!(!shears.is_correct_for_drops(82, &registries).unwrap());
        assert_eq!(shears.mining_speed(35, &registries).unwrap(), 5.0);
        assert_eq!(shears.mining_speed(317, &registries).unwrap(), 2.0);
        assert_eq!(shears.mining_speed(318, &registries).unwrap(), 2.0);
        assert_eq!(shears.damage_per_block, 1);
    }

    #[test]
    fn vanilla_non_tool_items_use_hand_defaults_and_unknown_item_ids_fail_closed() {
        use super::ItemStack;
        use super::{MiningAdapterError, MiningToolComponent};

        let registries = synthetic_tool_registry();
        let mace = MiningToolComponent::from_item_stack_with_registry(
            &ItemStack::new(1093, 1, 1),
            &registries,
        )
        .unwrap();
        assert_eq!(mace.default_mining_speed, 1.0);
        assert_eq!(mace.damage_per_block, 2);

        let stick = MiningToolComponent::from_item_stack_with_registry(
            &ItemStack::new(848, 1, 64),
            &registries,
        )
        .unwrap();
        assert_eq!(stick.default_mining_speed, 1.0);
        assert_eq!(stick.damage_per_block, 1);

        let vanilla_non_tool = MiningToolComponent::from_item_stack_with_registry(
            &ItemStack::new(5, 1, 1),
            &registries,
        )
        .unwrap();
        assert_eq!(vanilla_non_tool.default_mining_speed, 1.0);
        assert_eq!(vanilla_non_tool.damage_per_block, 1);
        assert_eq!(
            MiningToolComponent::from_item_stack_with_registry(
                &ItemStack::new(i32::MAX, 1, 1),
                &registries,
            ),
            Err(MiningAdapterError::MissingItemRegistryEntry(i32::MAX))
        );
    }

    #[test]
    fn explicit_tool_component_overrides_the_vanilla_item_default() {
        use super::ItemStack;
        use super::MiningToolComponent;
        use serde_json::json;

        let registries = synthetic_tool_registry();
        let mut pickaxe = ItemStack::new(0, 1, 1);
        pickaxe.added_components.insert(
            "tool".to_owned(),
            json!({
                "rules": [{
                    "blocks": { "single": 1 },
                    "speed": 7.0
                }],
                "defaultMiningSpeed": 1.0,
                "damagePerBlock": 1
            }),
        );
        let tool =
            MiningToolComponent::from_item_stack_with_registry(&pickaxe, &registries).unwrap();
        assert_eq!(tool.mining_speed(1, &registries).unwrap(), 7.0);
    }

    #[test]
    fn air_classification_distinguishes_all_vanilla_air_states_and_unknown_ids() {
        assert_eq!(super::vanilla_block_is_air(0), Some(true)); // air
        let ranges = super::vanilla_block_mining_ranges();
        for range in ranges
            .iter()
            .filter(|range| matches!(range.block_name.as_str(), "cave_air" | "void_air"))
        {
            assert_eq!(super::vanilla_block_is_air(range.min_state), Some(true));
        }
        assert_eq!(super::vanilla_block_is_air(10), Some(false)); // dirt
        assert_eq!(super::vanilla_block_is_air(26_684), None);
    }

    #[test]
    fn vanilla_requires_tool_metadata_matches_1_21_1_block_settings() {
        assert_eq!(super::vanilla_block_requires_tool(1), Some(true)); // stone
        assert_eq!(super::vanilla_block_requires_tool(10), Some(false)); // dirt
        assert_eq!(super::vanilla_block_requires_tool(15), Some(false)); // oak planks
        assert_eq!(super::vanilla_block_requires_tool(2004), Some(true)); // cobweb
        assert_eq!(super::vanilla_block_requires_tool(26_684), None);
    }

    #[test]
    fn hand_mining_uses_non_harvest_divisor() {
        let delta = context().calculate_delta().unwrap();
        assert!((delta - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn correct_tool_uses_harvest_divisor_and_tool_speed() {
        let delta = MiningBreakContext {
            hardness: 1.5,
            tool_speed: 6.0,
            correct_tool: true,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert!((delta - (6.0 / 1.5 / 30.0)).abs() < 1.0e-6);
    }

    #[test]
    fn mining_efficiency_is_added_only_when_base_tool_speed_exceeds_one() {
        let context = MiningBreakContext {
            tool_speed: 1.0,
            mining_efficiency: 100.0,
            ..context()
        };
        assert!((context.calculate_delta().unwrap() - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn unused_conditional_attributes_are_not_read() {
        let context = MiningBreakContext {
            mining_efficiency: f32::NAN,
            submerged_mining_speed: f32::NAN,
            ..context()
        };
        assert!((context.calculate_delta().unwrap() - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn haste_fatigue_water_and_airborne_modifiers_follow_vanilla_order() {
        let context = MiningBreakContext {
            tool_speed: 6.0,
            correct_tool: true,
            mining_efficiency: 2.0,
            haste_amplifier: Some(0),
            fatigue_amplifier: Some(0),
            block_break_speed: 1.5,
            submerged: true,
            submerged_mining_speed: 0.2,
            on_ground: false,
            ..context()
        };
        let expected = (8.0 * 1.2 * 0.3 * 1.5 * 0.2 / 5.0) / 1.5 / 30.0;
        assert!((context.calculate_delta().unwrap() - expected).abs() < 1.0e-6);
    }

    #[test]
    fn fatigue_amplifiers_match_vanilla_multipliers() {
        let expected = [0.3, 0.09, 0.0027, 8.1e-4];
        for (amplifier, multiplier) in expected.into_iter().enumerate() {
            let delta = MiningBreakContext {
                fatigue_amplifier: Some(amplifier as u8),
                ..context()
            }
            .calculate_delta()
            .unwrap();
            assert!((delta - (multiplier / 150.0)).abs() < 1.0e-8);
        }
    }

    #[test]
    fn unbreakable_hardness_returns_zero_before_other_inputs_are_used() {
        let context = MiningBreakContext {
            hardness: -1.0,
            tool_speed: f32::NAN,
            ..context()
        };
        assert_eq!(context.calculate_delta().unwrap(), 0.0);
    }

    #[test]
    fn zero_hardness_preserves_positive_infinity_and_zero_over_zero_nan() {
        let instant = MiningBreakContext {
            hardness: 0.0,
            tool_speed: 1.0,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert_eq!(instant, f32::INFINITY);

        let no_speed = MiningBreakContext {
            hardness: 0.0,
            tool_speed: 0.0,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert!(no_speed.is_nan());
    }

    #[test]
    fn invalid_non_sentinel_negative_hardness_is_rejected() {
        let context = MiningBreakContext {
            hardness: -2.0,
            ..context()
        };
        assert_eq!(
            context.calculate_delta(),
            Err(MiningBreakError::InvalidInput("block hardness"))
        );
    }
}
