//! Unified client-side state fed by decoded Minecraft packets.

use serde_json::Value;
use thiserror::Error;

use crate::{
    entity_runtime::{
        EntityRuntime, EntityRuntimeError, EntityUpdate, VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID,
    },
    net::InboundPacket,
    player::{
        inventory_runtime::{InventoryRuntime, InventoryRuntimeError, InventoryUpdate},
        state::{PlayerState, PlayerStateError, PlayerUpdate},
    },
    protocol::schema::ProtocolState,
    recipe_runtime::{CookingKind, RecipeRuntime, RecipeRuntimeError, StonecuttingRecipe},
    world::runtime::{ClientWorld, ClientWorldError, WorldUpdate},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientUpdate {
    Ignored,
    RegistryUpdated { is_dimension_registry: bool },
    TagsUpdated,
    FeatureFlagsUpdated,
    RecipesUpdated { cooking_recipes: usize },
    PlayerJoined { entity_id: i32, dimension_id: i32 },
    World(WorldUpdate),
    Entity(EntityUpdate),
    Player(PlayerUpdate),
    Inventory(InventoryUpdate),
}

/// Server-synchronized Beacon menu properties. Effect IDs are zero-based
/// registry IDs; the wire property uses zero to represent an absent effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrafterProperties {
    /// true means the corresponding input slot accepts items.
    pub enabled_slots: [bool; 9],
    pub triggered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeaconProperties {
    pub level: i16,
    pub primary_effect_id: Option<i32>,
    pub secondary_effect_id: Option<i32>,
}

#[derive(Debug, Error)]
pub enum ClientStateError {
    #[error("Join Game packet is missing a valid player entity ID")]
    InvalidPlayerEntityId,
    #[error(transparent)]
    World(#[from] ClientWorldError),
    #[error(transparent)]
    Entity(#[from] EntityRuntimeError),
    #[error(transparent)]
    Player(#[from] PlayerStateError),
    #[error(transparent)]
    Inventory(#[from] InventoryRuntimeError),
    #[error(transparent)]
    Recipes(#[from] RecipeRuntimeError),
}

/// Long-lived state snapshot for one connected Minecraft client.
///
/// Network framing and protocol phase transitions remain in the connection
/// object; this type owns the decoded game state consumed by agent logic.
#[derive(Debug, Default)]
pub struct ClientState {
    world: ClientWorld,
    entities: EntityRuntime,
    player: PlayerState,
    inventory: InventoryRuntime,
    recipes: RecipeRuntime,
}

impl ClientState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a decoded packet. Unknown packets are left untouched by state models.
    pub fn apply_inbound(
        &mut self,
        packet: &InboundPacket,
    ) -> Result<ClientUpdate, ClientStateError> {
        let (Some(name), Some(data)) = (packet.name.as_deref(), packet.data.as_ref()) else {
            return Ok(ClientUpdate::Ignored);
        };

        match packet.state {
            ProtocolState::Configuration => match name {
                "registry_data" => {
                    let is_dimension_registry = self.world.apply_registry_packet(data)?;
                    return Ok(ClientUpdate::RegistryUpdated {
                        is_dimension_registry,
                    });
                }
                "tags" => {
                    self.world.apply_tags(data)?;
                    self.recipes.refresh_fuel_items(self.world.registries());
                    self.refresh_furnace_slot_rules();
                    self.refresh_beacon_slot_rules();
                    return Ok(ClientUpdate::TagsUpdated);
                }
                "feature_flags" => {
                    self.world.apply_feature_flags(data)?;
                    return Ok(ClientUpdate::FeatureFlagsUpdated);
                }
                _ => {}
            },
            ProtocolState::Play => {
                if name == "login" {
                    let entity_id = data
                        .get("entityId")
                        .and_then(Value::as_i64)
                        .and_then(|value| i32::try_from(value).ok())
                        .ok_or(ClientStateError::InvalidPlayerEntityId)?;
                    let update = self.world.apply_play_packet(name, data)?;
                    let dimension_id = match update {
                        WorldUpdate::DimensionChanged { dimension_id } => dimension_id,
                        _ => return Ok(ClientUpdate::World(update)),
                    };
                    self.player
                        .apply_join(entity_id, data.get("worldState").unwrap_or(&Value::Null));
                    return Ok(ClientUpdate::PlayerJoined {
                        entity_id,
                        dimension_id,
                    });
                }

                let world_update = self.world.apply_play_packet(name, data)?;
                if world_update != WorldUpdate::Ignored {
                    // A respawn replaces the client world. Entity IDs may be
                    // reused by the server, so retaining old tracked entities
                    // would let stale positions/metadata leak into the new world.
                    if name == "respawn"
                        && matches!(world_update, WorldUpdate::DimensionChanged { .. })
                    {
                        self.entities = EntityRuntime::default();
                        self.player
                            .apply_respawn(data.get("worldState").unwrap_or(&Value::Null));
                        self.inventory = InventoryRuntime::default();
                    }
                    return Ok(ClientUpdate::World(world_update));
                }

                // Join Game establishes the local player directly; unlike
                // remote players and mobs, it has no Spawn Entity record.
                // Route self-owned entity components to PlayerState and keep
                // remote entities in EntityStore.
                if self.player.entity_id().is_some_and(|entity_id| {
                    data.get("entityId")
                        .and_then(Value::as_i64)
                        .and_then(|value| i32::try_from(value).ok())
                        == Some(entity_id)
                }) {
                    match name {
                        "entity_velocity" => {
                            let player_update = self.player.apply_entity_velocity(data)?;
                            return Ok(ClientUpdate::Player(player_update));
                        }
                        "entity_metadata" => {
                            let player_update = self.player.apply_entity_metadata(data)?;
                            return Ok(ClientUpdate::Player(player_update));
                        }
                        "entity_effect" => {
                            let player_update = self.player.apply_entity_effect(data)?;
                            return Ok(ClientUpdate::Player(player_update));
                        }
                        "remove_entity_effect" => {
                            let player_update = self.player.remove_entity_effect(data)?;
                            return Ok(ClientUpdate::Player(player_update));
                        }
                        "entity_update_attributes" => {
                            let (entity_id, updates) =
                                EntityRuntime::decode_attribute_updates(data)?;
                            debug_assert_eq!(self.player.entity_id(), Some(entity_id));
                            let player_update = self.player.apply_attribute_updates(updates);
                            return Ok(ClientUpdate::Player(player_update));
                        }
                        _ => {}
                    }
                }

                let item_entity_type_id = self
                    .world
                    .registries()
                    .registry_id("minecraft:entity_type", "minecraft:item")
                    .or(Some(VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID));
                let entity_update = self.entities.apply_packet_with_item_entity_type(
                    name,
                    data,
                    item_entity_type_id,
                )?;
                if name == "set_passengers"
                    && let (Some(player_id), Some(vehicle_id)) = (
                        self.player.entity_id(),
                        data.get("entityId")
                            .and_then(Value::as_i64)
                            .and_then(|value| i32::try_from(value).ok()),
                    )
                {
                    let passenger_ids = data
                        .get("passengers")
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(|value| {
                                    value
                                        .as_i64()
                                        .and_then(|number| i32::try_from(number).ok())
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if passenger_ids.contains(&player_id)
                        || self.player.vehicle_id() == Some(vehicle_id)
                    {
                        self.player
                            .apply_vehicle_passenger_list(vehicle_id, &passenger_ids);
                    }
                }
                if name == "entity_destroy"
                    && let Some(entity_ids) = data.get("entityIds").and_then(Value::as_array)
                {
                    for entity_id in entity_ids.iter().filter_map(|value| {
                        value.as_i64().and_then(|number| i32::try_from(number).ok())
                    }) {
                        self.inventory.observe_item_entity_removed(entity_id);
                        self.player.clear_vehicle_if(entity_id);
                    }
                }
                if entity_update != EntityUpdate::Ignored {
                    return Ok(ClientUpdate::Entity(entity_update));
                }

                let player_update = self.player.apply_packet(name, data)?;
                if player_update != PlayerUpdate::Ignored {
                    return Ok(ClientUpdate::Player(player_update));
                }

                if name == "declare_recipes" {
                    let cooking_recipes = self.recipes.apply_declare_recipes(data)?;
                    self.refresh_furnace_slot_rules();
                    return Ok(ClientUpdate::RecipesUpdated { cooking_recipes });
                }

                let inventory_update = self.inventory.apply_packet(name, data)?;
                if name == "window_items" {
                    self.refresh_furnace_slot_rules();
                    self.refresh_beacon_slot_rules();
                }
                if inventory_update != InventoryUpdate::Ignored {
                    return Ok(ClientUpdate::Inventory(inventory_update));
                }
            }
            _ => {}
        }

        Ok(ClientUpdate::Ignored)
    }

    pub fn world(&self) -> &ClientWorld {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut ClientWorld {
        &mut self.world
    }

    pub fn entities(&self) -> &EntityRuntime {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut EntityRuntime {
        &mut self.entities
    }

    pub fn player(&self) -> &PlayerState {
        &self.player
    }

    pub fn player_mut(&mut self) -> &mut PlayerState {
        &mut self.player
    }

    pub fn inventory(&self) -> &InventoryRuntime {
        &self.inventory
    }

    pub fn inventory_mut(&mut self) -> &mut InventoryRuntime {
        &mut self.inventory
    }

    /// Resolve the active screen handler's quick-move route with synchronized
    /// recipe and fuel knowledge where the vanilla handler requires it.
    pub fn quick_move_inventory_targets(
        &self,
        source_slot: i16,
    ) -> Result<Vec<usize>, ClientStateError> {
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;

        if window.inventory_type_key.as_deref() == Some("minecraft:stonecutter") {
            const STONECUTTER_MENU_SLOTS: usize = 38;
            let actual_slots = window.container.slots.len();
            if actual_slots != STONECUTTER_MENU_SLOTS {
                return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                    inventory_type: window.inventory_type.unwrap_or(-1),
                    expected_slots: STONECUTTER_MENU_SLOTS,
                    actual_slots,
                }
                .into());
            }
            let source_index = usize::try_from(source_slot)
                .ok()
                .filter(|index| *index < actual_slots)
                .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                    window_id: i32::from(window_id),
                    slot: source_slot,
                    slot_count: actual_slots,
                })?;
            let is_stonecutting_input =
                if source_index < 2 || window.container.slots[source_index].is_empty() {
                    false
                } else {
                    let item_id = window.container.slots[source_index].item_id;
                    self.recipes
                        .is_stonecutting_input(item_id)
                        .ok_or(InventoryRuntimeError::StonecuttingKnowledgeUnavailable)?
                };
            return Ok(self
                .inventory
                .stonecutter_quick_move_targets(source_slot, is_stonecutting_input)?);
        }

        if window.inventory_type_key.as_deref() == Some("minecraft:crafter_3x3") {
            let _ = self
                .crafter_properties()?
                .ok_or(InventoryRuntimeError::CrafterKnowledgeUnavailable)?;
            return Ok(self.inventory.crafter_quick_move_targets(source_slot)?);
        }

        if window.inventory_type_key.as_deref() == Some("minecraft:beacon") {
            let payment_items = self
                .world
                .registries()
                .tag("minecraft:item", "minecraft:beacon_payment_items");
            return Ok(self
                .inventory
                .beacon_quick_move_targets(source_slot, payment_items)?);
        }

        let cooking_kind = match window.inventory_type_key.as_deref() {
            Some("minecraft:furnace") => Some(CookingKind::Smelting),
            Some("minecraft:blast_furnace") => Some(CookingKind::Blasting),
            Some("minecraft:smoker") => Some(CookingKind::Smoking),
            _ => None,
        };
        let Some(cooking_kind) = cooking_kind else {
            return Ok(self.inventory.quick_move_targets(source_slot)?);
        };

        let source_index = usize::try_from(source_slot)
            .ok()
            .filter(|index| *index < window.container.slots.len())
            .ok_or(InventoryRuntimeError::InvalidSlotIndex {
                window_id: i32::from(window_id),
                slot: source_slot,
                slot_count: window.container.slots.len(),
            })?;

        let (is_smeltable, is_fuel) = if source_index < 3 {
            (false, false)
        } else {
            if !self.recipes.recipes_received() || !self.recipes.fuel_tags_ready() {
                return Err(InventoryRuntimeError::FurnaceKnowledgeUnavailable.into());
            }
            let item_id = window.container.slots[source_index].item_id;
            let is_smeltable = self.recipes.is_smeltable(cooking_kind, item_id);
            let is_fuel = self
                .recipes
                .is_fuel(item_id)
                .ok_or(InventoryRuntimeError::FurnaceKnowledgeUnavailable)?;
            (is_smeltable, is_fuel)
        };

        Ok(self
            .inventory
            .furnace_quick_move_targets(source_slot, is_smeltable, is_fuel)?)
    }

    /// Resolve the server-declared Stonecutter recipe list for the current
    /// input stack. The returned order is the button ID order used by the
    /// vanilla StonecutterScreen.
    pub fn stonecutter_recipe_candidates(
        &self,
    ) -> Result<Vec<&StonecuttingRecipe>, ClientStateError> {
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:stonecutter") {
            return Err(
                InventoryRuntimeError::UnsupportedQuickMoveHandler(window.inventory_type).into(),
            );
        }

        const STONECUTTER_MENU_SLOTS: usize = 38;
        let actual_slots = window.container.slots.len();
        if actual_slots != STONECUTTER_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: STONECUTTER_MENU_SLOTS,
                actual_slots,
            }
            .into());
        }

        let input = &window.container.slots[0];
        if input.is_empty() {
            return Ok(Vec::new());
        }
        self.recipes
            .stonecutting_recipes_for_item(input.item_id)
            .ok_or(InventoryRuntimeError::StonecuttingKnowledgeUnavailable.into())
    }

    /// Return the active Crafter's server-synchronized input-enable and trigger state.
    /// None means at least one of its ten handler properties has not arrived yet.
    pub fn crafter_properties(&self) -> Result<Option<CrafterProperties>, ClientStateError> {
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:crafter_3x3") {
            return Err(
                InventoryRuntimeError::UnsupportedQuickMoveHandler(window.inventory_type).into(),
            );
        }
        const CRAFTER_MENU_SLOTS: usize = 46;
        let actual_slots = window.container.slots.len();
        if actual_slots != CRAFTER_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: CRAFTER_MENU_SLOTS,
                actual_slots,
            }
            .into());
        }

        let mut enabled_slots = [false; 9];
        for (slot, enabled) in enabled_slots.iter_mut().enumerate() {
            let Some(value) = window.properties.get(&(slot as i16)).copied() else {
                return Ok(None);
            };
            *enabled = match value {
                0 => true,
                1 => false,
                _ => return Err(InventoryRuntimeError::InvalidField("crafter slot state").into()),
            };
        }
        let Some(triggered) = window.properties.get(&9).copied() else {
            return Ok(None);
        };
        let triggered = match triggered {
            0 => false,
            1 => true,
            _ => {
                return Err(
                    InventoryRuntimeError::InvalidField("crafter triggered property").into(),
                );
            }
        };

        Ok(Some(CrafterProperties {
            enabled_slots,
            triggered,
        }))
    }

    /// Read one Crafter input slot's enabled state as soon as its property arrives.
    /// This avoids waiting for unrelated grid properties before acting on a known slot.
    pub fn crafter_slot_enabled(&self, slot: u8) -> Result<Option<bool>, ClientStateError> {
        if slot >= 9 {
            return Err(InventoryRuntimeError::InvalidField("crafter slot index").into());
        }
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:crafter_3x3") {
            return Err(
                InventoryRuntimeError::UnsupportedQuickMoveHandler(window.inventory_type).into(),
            );
        }
        if window.container.slots.len() != 46 {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: 46,
                actual_slots: window.container.slots.len(),
            }
            .into());
        }
        match window.properties.get(&i16::from(slot)).copied() {
            None => Ok(None),
            Some(0) => Ok(Some(true)),
            Some(1) => Ok(Some(false)),
            Some(_) => Err(InventoryRuntimeError::InvalidField("crafter slot state").into()),
        }
    }

    /// Return the active Lectern's server-synchronized zero-based page index.
    /// None means the handler has opened but its page property has not arrived yet.
    pub fn lectern_page(&self) -> Result<Option<i16>, ClientStateError> {
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:lectern") {
            return Err(
                InventoryRuntimeError::UnsupportedQuickMoveHandler(window.inventory_type).into(),
            );
        }
        const LECTERN_MENU_SLOTS: usize = 1;
        let actual_slots = window.container.slots.len();
        if actual_slots != LECTERN_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: LECTERN_MENU_SLOTS,
                actual_slots,
            }
            .into());
        }
        Ok(window.properties.get(&0).copied())
    }

    fn refresh_beacon_slot_rules(&mut self) {
        let payment_items = self
            .world
            .registries()
            .tag("minecraft:item", "minecraft:beacon_payment_items");
        self.inventory.set_beacon_slot_rules(payment_items);
    }

    /// Return the active Beacon's synchronized level and selected effects.
    /// None means one or more of its three ScreenHandler properties have not arrived.
    pub fn beacon_properties(&self) -> Result<Option<BeaconProperties>, ClientStateError> {
        let window_id = self
            .inventory
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if window.inventory_type_key.as_deref() != Some("minecraft:beacon") {
            return Err(
                InventoryRuntimeError::UnsupportedQuickMoveHandler(window.inventory_type).into(),
            );
        }
        const BEACON_MENU_SLOTS: usize = 37;
        let actual_slots = window.container.slots.len();
        if actual_slots != BEACON_MENU_SLOTS {
            return Err(InventoryRuntimeError::InvalidQuickMoveLayout {
                inventory_type: window.inventory_type.unwrap_or(-1),
                expected_slots: BEACON_MENU_SLOTS,
                actual_slots,
            }
            .into());
        }
        let (Some(level), Some(primary), Some(secondary)) = (
            window.properties.get(&0).copied(),
            window.properties.get(&1).copied(),
            window.properties.get(&2).copied(),
        ) else {
            return Ok(None);
        };
        let decode_effect =
            |value: i16, field: &'static str| -> Result<Option<i32>, ClientStateError> {
                if value == 0 {
                    Ok(None)
                } else if value > 0 {
                    Ok(Some(i32::from(value) - 1))
                } else {
                    Err(InventoryRuntimeError::InvalidField(field).into())
                }
            };
        Ok(Some(BeaconProperties {
            level,
            primary_effect_id: decode_effect(primary, "beacon primary-effect property")?,
            secondary_effect_id: decode_effect(secondary, "beacon secondary-effect property")?,
        }))
    }

    fn refresh_furnace_slot_rules(&mut self) {
        let Some(window_id) = self.inventory.opened_window_id() else {
            return;
        };
        let Some(window) = self.inventory.window(window_id) else {
            return;
        };
        let cooking_kind = match window.inventory_type_key.as_deref() {
            Some("minecraft:furnace") => CookingKind::Smelting,
            Some("minecraft:blast_furnace") => CookingKind::Blasting,
            Some("minecraft:smoker") => CookingKind::Smoking,
            _ => return,
        };
        let cooking_inputs = self.recipes.cooking_inputs(cooking_kind);
        let fuel_items = self.recipes.fuel_items();
        self.inventory
            .set_furnace_slot_rules(cooking_inputs, fuel_items);
    }

    pub fn recipes(&self) -> &RecipeRuntime {
        &self.recipes
    }

    pub fn player_entity_id(&self) -> Option<i32> {
        self.player.entity_id()
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use serde_json::{Value, json};

    use super::{ClientState, ClientUpdate, WorldUpdate};
    use crate::{
        entity_runtime::EntityUpdate,
        net::InboundPacket,
        player::{
            inventory_runtime::{InventoryRuntimeError, InventoryUpdate},
            state::{GameMode, PlayerUpdate},
        },
        protocol::schema::ProtocolState,
    };

    fn packet(state: ProtocolState, name: &str, data: Value) -> InboundPacket {
        InboundPacket {
            state,
            id: 0,
            name: Some(name.to_owned()),
            data: Some(data),
            body: Bytes::new(),
        }
    }

    fn dimension_registry() -> Value {
        json!({
            "id": "minecraft:dimension_type",
            "entries": [{
                "key": "minecraft:overworld",
                "value": {
                    "min_y": { "$mcai_nbt": { "type": "int", "value": -64 } },
                    "height": { "$mcai_nbt": { "type": "int", "value": 384 } },
                    "logical_height": { "$mcai_nbt": { "type": "int", "value": 384 } }
                }
            }]
        })
    }

    fn spawn_entity() -> Value {
        json!({
            "entityId": 99,
            "objectUUID": "00000000-0000-0000-0000-000000000099",
            "type": 2,
            "x": 1.0,
            "y": 70.0,
            "z": 2.0,
            "pitch": 0,
            "yaw": 0,
            "headPitch": 0,
            "objectData": 0,
            "velocity": { "x": 0, "y": 0, "z": 0 }
        })
    }

    #[test]
    fn local_player_effect_packets_bypass_remote_entity_store() {
        let mut state = ClientState::new();
        state
            .player_mut()
            .apply_join(2, &json!({ "gamemode": "survival" }));

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "entity_effect",
                    json!({
                        "entityId": 2,
                        "effectId": 1,
                        "amplifier": 0,
                        "duration": 200,
                        "flags": 3
                    }),
                ))
                .unwrap(),
            ClientUpdate::Player(PlayerUpdate::EffectChanged { effect_id: 1 })
        );
        assert_eq!(state.player().effects()[&1].duration_ticks, 200);
        assert!(state.entities().store().get(2).is_none());

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "remove_entity_effect",
                    json!({ "entityId": 2, "effectId": 1 }),
                ))
                .unwrap(),
            ClientUpdate::Player(PlayerUpdate::EffectRemoved {
                effect_id: 1,
                existed: true
            })
        );
        assert!(state.player().effects().is_empty());

        state
            .apply_inbound(&packet(ProtocolState::Play, "spawn_entity", spawn_entity()))
            .unwrap();
        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "entity_effect",
                    json!({
                        "entityId": 99,
                        "effectId": 1,
                        "amplifier": 1,
                        "duration": 100,
                        "flags": 0
                    }),
                ))
                .unwrap(),
            ClientUpdate::Entity(EntityUpdate::EffectChanged {
                entity_id: 99,
                effect_id: 1
            })
        );
        assert_eq!(
            state.entities().store().get(99).unwrap().effects[&1].amplifier,
            1
        );
    }

    #[test]
    fn local_player_velocity_packets_bypass_remote_entity_store() {
        let mut state = ClientState::new();
        state
            .player_mut()
            .apply_join(2, &json!({ "gamemode": "survival" }));

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "entity_velocity",
                    json!({
                        "entityId": 2,
                        "velocity": { "x": 8000, "y": -4000, "z": 2000 }
                    }),
                ))
                .unwrap(),
            ClientUpdate::Player(PlayerUpdate::VelocityChanged)
        );
        assert_eq!(state.player().velocity(), Some([1.0, -0.5, 0.25]));
        assert!(state.entities().store().get(2).is_none());
    }

    #[test]
    fn player_packets_are_dispatched_into_the_unified_client_state() {
        let mut state = ClientState::new();

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "update_health",
                    json!({
                        "health": 18.0,
                        "food": 17,
                        "foodSaturation": 3.5
                    }),
                ))
                .unwrap(),
            ClientUpdate::Player(PlayerUpdate::VitalsChanged)
        );
        assert_eq!(state.player().health(), Some(18.0));
        assert_eq!(state.player().food(), Some(17));
        assert_eq!(state.player().food_saturation(), Some(3.5));

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "game_state_change",
                    json!({ "reason": "change_game_mode", "gameMode": 2.0 }),
                ))
                .unwrap(),
            ClientUpdate::Player(PlayerUpdate::GameModeChanged(GameMode::Adventure))
        );
        assert_eq!(state.player().game_mode(), Some(GameMode::Adventure));
    }

    #[test]
    fn furnace_input_slot_uses_the_matching_synchronized_cooking_recipe_set() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 14,
                    "windowTitle": { "text": "Furnace" }
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 39],
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();
        {
            let window = state.inventory().window(4).unwrap();
            assert!(!window.container.rules[0].can_insert);
            assert!(!window.container.rules[1].can_insert);
        }

        let iron_ore = crate::player::inventory::vanilla_item_id("iron_ore").unwrap();
        let gold_ore = crate::player::inventory::vanilla_item_id("gold_ore").unwrap();
        let coal = crate::player::inventory::vanilla_item_id("coal").unwrap();
        let stone = crate::player::inventory::vanilla_item_id("stone").unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "declare_recipes",
                json!({
                    "recipes": [
                        {
                            "name": "minecraft:iron_from_iron_ore",
                            "type": "minecraft:smelting",
                            "data": { "ingredient": [{ "itemCount": 1, "itemId": iron_ore }] }
                        },
                        {
                            "name": "minecraft:gold_from_gold_ore",
                            "type": "minecraft:blasting",
                            "data": { "ingredient": [{ "itemCount": 1, "itemId": gold_ore }] }
                        }
                    ]
                }),
            ))
            .unwrap();

        let window = state.inventory().window(4).unwrap();
        let input = &window.container.rules[0];
        assert!(input.can_insert_stack(&crate::player::inventory::ItemStack::new(iron_ore, 1, 64)));
        assert!(
            !input.can_insert_stack(&crate::player::inventory::ItemStack::new(gold_ore, 1, 64))
        );
        assert!(!input.can_insert_stack(&crate::player::inventory::ItemStack::new(stone, 1, 64)));
        assert!(
            !window.container.rules[1]
                .can_insert_stack(&crate::player::inventory::ItemStack::new(coal, 1, 64))
        );
        assert!(!window.container.rules[2].can_insert);
    }

    #[test]
    fn declare_recipes_are_dispatched_into_client_state() {
        let mut state = ClientState::new();
        let update = state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "declare_recipes",
                json!({
                    "recipes": [{
                        "name": "minecraft:iron_from_iron_ore",
                        "type": "minecraft:smelting",
                        "data": {
                            "ingredient": [
                                { "itemCount": 1, "itemId": 42 },
                                { "itemCount": 1, "itemId": 43 }
                            ]
                        }
                    }]
                }),
            ))
            .unwrap();

        assert_eq!(update, ClientUpdate::RecipesUpdated { cooking_recipes: 1 });
        assert!(state.recipes().recipes_received());
        assert!(
            state
                .recipes()
                .is_smeltable(crate::recipe_runtime::CookingKind::Smelting, 42)
        );
    }

    #[test]
    fn item_tags_refresh_fuel_knowledge_during_configuration() {
        let mut state = ClientState::new();
        let mut item_tags = vec![json!({
            "tagName": "minecraft:non_flammable_wood",
            "entries": [999]
        })];
        for name in [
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
        ] {
            item_tags.push(json!({ "tagName": name, "entries": [803] }));
        }

        state
            .apply_inbound(&packet(
                ProtocolState::Configuration,
                "tags",
                json!({ "tags": [{ "tagType": "minecraft:item", "tags": item_tags }] }),
            ))
            .unwrap();

        assert!(state.recipes().fuel_tags_ready());
        assert_eq!(state.recipes().is_fuel(803), Some(true));
    }

    #[test]
    fn inventory_packets_update_the_unified_client_state() {
        let mut state = ClientState::new();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        items[36] = json!({ "itemCount": 3, "itemId": 5 });

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "window_items",
                    json!({
                        "windowId": 0,
                        "stateId": 7,
                        "items": items,
                        "carriedItem": { "itemCount": 0 }
                    }),
                ))
                .unwrap(),
            ClientUpdate::Inventory(InventoryUpdate::PlayerInventorySynced { slots: 46 })
        );
        assert_eq!(state.inventory().hotbar_slot(0).unwrap().item_id, 5);
    }

    #[test]
    fn local_player_passenger_is_tracked_without_a_phantom_entity() {
        let mut state = ClientState::new();
        state
            .player_mut()
            .apply_join(7, &json!({ "gamemode": "survival" }));
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "spawn_entity",
                spawn_entity(),
            ))
            .unwrap();

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "set_passengers",
                    json!({ "entityId": 99, "passengers": [7] }),
                ))
                .unwrap(),
            ClientUpdate::Entity(EntityUpdate::PassengersChanged {
                vehicle_id: 99,
                passengers: 1
            })
        );
        assert_eq!(state.player().vehicle_id(), Some(99));
        assert_eq!(state.entities().store().get(99).unwrap().passengers, vec![7]);
        assert!(state.entities().store().get(7).is_none());

        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "set_passengers",
                json!({ "entityId": 99, "passengers": [] }),
            ))
            .unwrap();
        assert_eq!(state.player().vehicle_id(), None);

        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "set_passengers",
                json!({ "entityId": 99, "passengers": [123] }),
            ))
            .unwrap();
        assert_eq!(
            state.entities().store().get(99).unwrap().passengers,
            vec![123]
        );
        assert!(state.entities().store().get(123).is_none());

        // A vehicle can be outside the local tracking range too; retain the
        // player relationship without creating a vehicle entity.
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "set_passengers",
                json!({ "entityId": 404, "passengers": [7] }),
            ))
            .unwrap();
        assert_eq!(state.player().vehicle_id(), Some(404));
        assert!(state.entities().store().get(404).is_none());
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "set_passengers",
                json!({ "entityId": 404, "passengers": [] }),
            ))
            .unwrap();
        assert_eq!(state.player().vehicle_id(), None);

        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "set_passengers",
                json!({ "entityId": 99, "passengers": [7] }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "entity_destroy",
                json!({ "entityIds": [99] }),
            ))
            .unwrap();
        assert_eq!(state.player().vehicle_id(), None);
    }

    #[test]
    fn configuration_play_world_and_entity_packets_share_one_state() {
        let mut state = ClientState::new();
        let registry = packet(
            ProtocolState::Configuration,
            "registry_data",
            dimension_registry(),
        );
        assert_eq!(
            state.apply_inbound(&registry).unwrap(),
            ClientUpdate::RegistryUpdated {
                is_dimension_registry: true
            }
        );

        let join = packet(
            ProtocolState::Play,
            "login",
            json!({
                "entityId": 7,
                "worldState": { "dimension": 0, "gamemode": "survival" }
            }),
        );
        assert_eq!(
            state.apply_inbound(&join).unwrap(),
            ClientUpdate::PlayerJoined {
                entity_id: 7,
                dimension_id: 0
            }
        );
        assert_eq!(state.player_entity_id(), Some(7));
        assert_eq!(state.player().game_mode(), Some(GameMode::Survival));
        assert_eq!(
            state.world().dimension().unwrap().key,
            "minecraft:overworld"
        );

        let spawn = packet(ProtocolState::Play, "spawn_entity", spawn_entity());
        assert_eq!(
            state.apply_inbound(&spawn).unwrap(),
            ClientUpdate::Entity(EntityUpdate::Spawned { entity_id: 99 })
        );
        assert_eq!(
            state.entities().store().get(99).unwrap().transform.position,
            [1.0, 70.0, 2.0]
        );

        let movement = packet(
            ProtocolState::Play,
            "rel_entity_move",
            json!({
                "entityId": 99,
                "dX": 2048,
                "dY": 0,
                "dZ": -4096,
                "onGround": true
            }),
        );
        assert_eq!(
            state.apply_inbound(&movement).unwrap(),
            ClientUpdate::Entity(EntityUpdate::Moved { entity_id: 99 })
        );
        assert_eq!(
            state.entities().store().get(99).unwrap().transform.position,
            [1.5, 70.0, 1.0]
        );

        let respawn = packet(
            ProtocolState::Play,
            "respawn",
            json!({ "worldState": { "dimension": 0, "gamemode": "adventure" } }),
        );
        assert_eq!(
            state.apply_inbound(&respawn).unwrap(),
            ClientUpdate::World(WorldUpdate::DimensionChanged { dimension_id: 0 })
        );
        assert!(state.entities().store().is_empty());
        // Respawn does not change the connection's local player entity ID.
        assert_eq!(state.player_entity_id(), Some(7));
        assert_eq!(state.player().game_mode(), Some(GameMode::Adventure));

        let unknown = InboundPacket {
            state: ProtocolState::Play,
            id: 127,
            name: None,
            data: None,
            body: Bytes::from_static(&[0xde, 0xad]),
        };
        assert_eq!(
            state.apply_inbound(&unknown).unwrap(),
            ClientUpdate::Ignored
        );
    }

    #[test]
    fn item_entity_metadata_uses_static_vanilla_type_id_when_registry_is_absent() {
        let mut state = ClientState::new();
        let mut spawn = spawn_entity();
        spawn["type"] = json!(99);
        state
            .apply_inbound(&packet(ProtocolState::Play, "spawn_entity", spawn))
            .unwrap();

        let metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({
                "entityId": 99,
                "metadata": [{
                    "key": 8,
                    "type": "item_stack",
                    "value": {
                        "itemCount": 1,
                        "itemId": 1,
                        "components": [],
                        "removeComponents": []
                    }
                }]
            }),
        );
        assert_eq!(
            state.apply_inbound(&metadata).unwrap(),
            ClientUpdate::Entity(EntityUpdate::MetadataChanged {
                entity_id: 99,
                entries: 1
            })
        );
        // The synthetic entity type 99 is not the pinned item type, so the
        // vanilla fallback must not classify its index 8 as an item stack.
        assert!(
            state
                .entities()
                .store()
                .get(99)
                .unwrap()
                .item_stack
                .is_none()
        );

        let mut item_state = ClientState::new();
        let mut item_spawn = spawn_entity();
        item_spawn["type"] = json!(58);
        item_state
            .apply_inbound(&packet(ProtocolState::Play, "spawn_entity", item_spawn))
            .unwrap();
        let item_metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({
                "entityId": 99,
                "metadata": [{
                    "key": 8,
                    "type": "item_stack",
                    "value": {
                        "itemCount": 1,
                        "itemId": 1,
                        "components": [],
                        "removeComponents": []
                    }
                }]
            }),
        );
        assert_eq!(
            item_state.apply_inbound(&item_metadata).unwrap(),
            ClientUpdate::Entity(EntityUpdate::ItemStackChanged { entity_id: 99 })
        );
        let stack = item_state
            .entities()
            .store()
            .get(99)
            .unwrap()
            .item_stack
            .as_ref()
            .unwrap();
        assert_eq!(stack.item_id, 1);
        assert_eq!(stack.count, 1);
    }

    #[test]
    fn dynamic_item_entity_registry_id_overrides_vanilla_fallback() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Configuration,
                "registry_data",
                json!({
                    "id": "minecraft:entity_type",
                    "entries": [{ "key": "minecraft:item" }]
                }),
            ))
            .unwrap();
        let mut spawn = spawn_entity();
        spawn["type"] = json!(0);
        state
            .apply_inbound(&packet(ProtocolState::Play, "spawn_entity", spawn))
            .unwrap();
        let metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({
                "entityId": 99,
                "metadata": [{
                    "key": 8,
                    "type": "item_stack",
                    "value": {
                        "itemCount": 2,
                        "itemId": 1,
                        "components": [],
                        "removeComponents": []
                    }
                }]
            }),
        );
        assert_eq!(
            state.apply_inbound(&metadata).unwrap(),
            ClientUpdate::Entity(EntityUpdate::ItemStackChanged { entity_id: 99 })
        );
        assert_eq!(
            state
                .entities()
                .store()
                .get(99)
                .unwrap()
                .item_stack
                .as_ref()
                .unwrap()
                .count,
            2
        );
    }

    #[test]
    fn local_player_metadata_is_separate_from_remote_entities() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Configuration,
                "registry_data",
                dimension_registry(),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "login",
                json!({
                    "entityId": 2,
                    "worldState": { "dimension": 0, "gamemode": "survival" }
                }),
            ))
            .unwrap();

        let local_metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({
                "entityId": 2,
                "metadata": [
                    { "key": 0, "value": { "type": "byte", "value": 0 } },
                    { "key": 17, "value": { "type": "byte", "value": 127 } }
                ]
            }),
        );
        assert_eq!(
            state.apply_inbound(&local_metadata).unwrap(),
            ClientUpdate::Player(PlayerUpdate::MetadataChanged { entries: 2 })
        );
        assert_eq!(
            state.player().entity_metadata().get(&17),
            Some(&json!({ "type": "byte", "value": 127 }))
        );
        assert!(
            state.entities().store().get(2).is_none(),
            "local player must not be fabricated as a remote Spawn Entity"
        );

        let local_attributes = packet(
            ProtocolState::Play,
            "entity_update_attributes",
            json!({
                "entityId": 2,
                "properties": [
                    { "key": "generic.movement_speed", "value": 0.1, "modifiers": [] },
                    { "key": "generic.max_health", "value": 20.0, "modifiers": [] }
                ]
            }),
        );
        assert_eq!(
            state.apply_inbound(&local_attributes).unwrap(),
            ClientUpdate::Player(PlayerUpdate::AttributesChanged { attributes: 2 })
        );
        assert_eq!(state.player().attributes().get(&21).unwrap().value(), 0.1);
        assert_eq!(state.player().attributes().get(&18).unwrap().value(), 20.0);

        state
            .apply_inbound(&packet(ProtocolState::Play, "spawn_entity", spawn_entity()))
            .unwrap();
        let remote_metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({
                "entityId": 99,
                "metadata": [{ "key": 0, "value": { "type": "byte", "value": 1 } }]
            }),
        );
        assert_eq!(
            state.apply_inbound(&remote_metadata).unwrap(),
            ClientUpdate::Entity(EntityUpdate::MetadataChanged {
                entity_id: 99,
                entries: 1
            })
        );
        assert!(
            state
                .entities()
                .store()
                .get(99)
                .unwrap()
                .metadata
                .contains_key(&0)
        );

        let unknown_metadata = packet(
            ProtocolState::Play,
            "entity_metadata",
            json!({ "entityId": 404, "metadata": [] }),
        );
        assert!(
            state.apply_inbound(&unknown_metadata).is_err(),
            "unknown non-local entity metadata must remain a strict state error"
        );

        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "respawn",
                json!({ "worldState": { "dimension": 0, "gamemode": "adventure" } }),
            ))
            .unwrap();
        assert_eq!(state.player_entity_id(), Some(2));
        assert!(state.player().entity_metadata().is_empty());
    }

    fn full_item_fuel_tags_for_test() -> serde_json::Value {
        let mut tags = vec![json!({
            "tagName": "minecraft:non_flammable_wood",
            "entries": []
        })];
        for name in [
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
        ] {
            tags.push(json!({ "tagName": name, "entries": [] }));
        }
        json!({ "tags": [{ "tagType": "minecraft:item", "tags": tags }] })
    }

    #[test]
    fn stonecutter_quick_move_uses_synchronized_recipe_inputs() {
        let mut state = ClientState::new();
        let stone_id = crate::player::inventory::vanilla_item_id("stone").unwrap();
        let dirt_id = crate::player::inventory::vanilla_item_id("dirt").unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 24,
                    "windowTitle": { "text": "Stonecutter" }
                }),
            ))
            .unwrap();
        let mut items = vec![json!({ "itemCount": 0 }); 38];
        items[0] = json!({ "itemCount": 1, "itemId": stone_id });
        items[1] = json!({ "itemCount": 1, "itemId": stone_id });
        items[2] = json!({ "itemCount": 1, "itemId": stone_id });
        items[3] = json!({ "itemCount": 1, "itemId": dirt_id });
        items[29] = json!({ "itemCount": 1, "itemId": stone_id });
        items[30] = json!({ "itemCount": 1, "itemId": dirt_id });
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();

        assert!(matches!(
            state.quick_move_inventory_targets(2),
            Err(super::ClientStateError::Inventory(
                InventoryRuntimeError::StonecuttingKnowledgeUnavailable
            ))
        ));

        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "declare_recipes",
                json!({
                    "recipes": [{
                        "name": "minecraft:stone_slab_from_stone",
                        "type": "minecraft:stonecutting",
                        "data": {
                            "ingredient": [{ "itemCount": 1, "itemId": stone_id }],
                            "result": {
                                "itemCount": 1,
                                "itemId": crate::player::inventory::vanilla_item_id("stone_slab").unwrap()
                            }
                        }
                    }]
                }),
            ))
            .unwrap();

        assert_eq!(
            state.quick_move_inventory_targets(0).unwrap(),
            (2..38).collect::<Vec<_>>()
        );
        assert_eq!(
            state.quick_move_inventory_targets(1).unwrap(),
            (2..38).rev().collect::<Vec<_>>()
        );
        assert_eq!(state.quick_move_inventory_targets(2).unwrap(), vec![0]);
        assert_eq!(
            state.quick_move_inventory_targets(3).unwrap(),
            (29..38).collect::<Vec<_>>()
        );
        assert_eq!(state.quick_move_inventory_targets(29).unwrap(), vec![0]);
        assert_eq!(
            state.quick_move_inventory_targets(30).unwrap(),
            (2..29).collect::<Vec<_>>()
        );
        let candidates = state.stonecutter_recipe_candidates().unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates[0].result.item_id,
            crate::player::inventory::vanilla_item_id("stone_slab").unwrap()
        );
    }

    #[test]
    fn furnace_quick_move_uses_server_synced_recipe_and_fuel_membership() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Configuration,
                "tags",
                full_item_fuel_tags_for_test(),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "declare_recipes",
                json!({
                    "recipes": [
                        {
                            "name": "minecraft:iron_from_iron_ore",
                            "type": "minecraft:smelting",
                            "data": { "ingredient": [{ "itemCount": 1, "itemId": 42 }] }
                        },
                        {
                            "name": "minecraft:coal_recycle_fixture",
                            "type": "minecraft:smelting",
                            "data": { "ingredient": [{ "itemCount": 1, "itemId": 803 }] }
                        }
                    ]
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 14,
                    "windowTitle": { "text": "Furnace" }
                }),
            ))
            .unwrap();

        let mut items = vec![json!({ "itemCount": 0 }); 39];
        items[3] = json!({ "itemCount": 2, "itemId": 42 });
        items[4] = json!({ "itemCount": 3, "itemId": 81 });
        items[5] = json!({ "itemCount": 4, "itemId": 1 });
        items[30] = json!({ "itemCount": 5, "itemId": 1 });
        items[6] = json!({ "itemCount": 1, "itemId": 803 });
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 7,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();

        assert_eq!(state.quick_move_inventory_targets(3).unwrap(), vec![0]);
        assert_eq!(state.quick_move_inventory_targets(4).unwrap(), vec![1]);
        assert_eq!(
            state.quick_move_inventory_targets(5).unwrap(),
            (30..39).collect::<Vec<_>>()
        );
        assert_eq!(
            state.quick_move_inventory_targets(30).unwrap(),
            (3..30).collect::<Vec<_>>()
        );
        // When an item is both a recipe input and fuel, Vanilla prioritizes input.
        assert_eq!(state.quick_move_inventory_targets(6).unwrap(), vec![0]);
    }

    #[test]
    fn entity_destroy_publishes_the_last_item_entity_stack_lifecycle_event() {
        let mut state = ClientState::new();
        let item_entity_id = 77;
        let stone_id = crate::player::inventory::vanilla_item_id("stone").unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "spawn_entity",
                json!({
                    "entityId": item_entity_id,
                    "objectUUID": "00000000-0000-0000-0000-000000000077",
                    "type": crate::entity_runtime::VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID,
                    "x": 1.0,
                    "y": 70.0,
                    "z": 2.0,
                    "pitch": 0,
                    "yaw": 0,
                    "headPitch": 0,
                    "objectData": 0,
                    "velocity": { "x": 0, "y": 0, "z": 0 }
                }),
            ))
            .unwrap();

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "entity_metadata",
                    json!({
                        "entityId": item_entity_id,
                        "metadata": [{
                            "key": 8,
                            "type": "item_stack",
                            "value": {
                                "itemCount": 3,
                                "itemId": stone_id,
                                "components": [],
                                "removeComponents": []
                            }
                        }]
                    }),
                ))
                .unwrap(),
            ClientUpdate::Entity(EntityUpdate::ItemStackChanged {
                entity_id: item_entity_id
            })
        );
        state.inventory_mut().track_item_entity_stack(
            item_entity_id,
            &crate::player::inventory::ItemStack::new(stone_id, 3, 64),
        );

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "entity_destroy",
                    json!({ "entityIds": [item_entity_id, 999] }),
                ))
                .unwrap(),
            ClientUpdate::Entity(EntityUpdate::Removed { count: 1 })
        );
        assert!(state.entities().store().get(item_entity_id).is_none());

        let removed = state.inventory_mut().take_item_entity_removed_events();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].entity_id, item_entity_id);
        assert_eq!(removed[0].stack.item_id, stone_id);
        assert_eq!(removed[0].stack.count, 3);
        assert_eq!(
            removed[0].cause,
            crate::player::inventory_runtime::ItemEntityRemovalCause::Undetermined
        );
    }

    #[test]
    fn furnace_player_quick_move_refuses_unsynchronized_recipe_or_fuel_state() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 14,
                    "windowTitle": { "text": "Furnace" }
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 39],
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();

        assert!(matches!(
            state.quick_move_inventory_targets(3),
            Err(super::ClientStateError::Inventory(
                crate::player::inventory_runtime::InventoryRuntimeError::FurnaceKnowledgeUnavailable
            ))
        ));
    }

    #[test]
    fn lectern_page_tracks_server_property_updates() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 17,
                    "windowTitle": { "text": "Lectern" }
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": [json!({ "itemCount": 1, "itemId": 1 })],
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();
        assert_eq!(state.lectern_page().unwrap(), None);

        assert_eq!(
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "craft_progress_bar",
                    json!({ "windowId": 4, "property": 0, "value": 3 }),
                ))
                .unwrap(),
            ClientUpdate::Inventory(InventoryUpdate::WindowPropertyChanged {
                window_id: 4,
                property: 0,
                value: 3,
            })
        );
        assert_eq!(state.lectern_page().unwrap(), Some(3));
    }

    #[test]
    fn crafter_properties_wait_for_all_ten_handler_values_and_track_slot_state() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 7,
                    "windowTitle": { "text": "Crafter" }
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 46],
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();
        assert_eq!(state.crafter_properties().unwrap(), None);
        assert_eq!(state.crafter_slot_enabled(2).unwrap(), None);
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "craft_progress_bar",
                json!({ "windowId": 4, "property": 2, "value": 1 }),
            ))
            .unwrap();
        assert_eq!(state.crafter_slot_enabled(2).unwrap(), Some(false));
        assert_eq!(state.crafter_slot_enabled(1).unwrap(), None);
        assert_eq!(state.crafter_properties().unwrap(), None);

        for property in 0..10 {
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "craft_progress_bar",
                    json!({
                        "windowId": 4,
                        "property": property,
                        "value": if property == 2 { 1 } else { 0 }
                    }),
                ))
                .unwrap();
        }
        assert_eq!(
            state.crafter_properties().unwrap(),
            Some(super::CrafterProperties {
                enabled_slots: [true, true, false, true, true, true, true, true, true],
                triggered: false
            })
        );
        assert!(!state.inventory().window(4).unwrap().container.rules[2].can_insert);
    }

    #[test]
    fn beacon_payment_tag_controls_quick_move_and_slot_acceptance() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 9,
                    "windowTitle": { "text": "Beacon" }
                }),
            ))
            .unwrap();
        let mut items = vec![json!({ "itemCount": 0 }); 37];
        items[1] = json!({ "itemCount": 1, "itemId": 5 });
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();

        assert!(matches!(
            state.quick_move_inventory_targets(1),
            Err(super::ClientStateError::Inventory(
                crate::player::inventory_runtime::InventoryRuntimeError::BeaconPaymentKnowledgeUnavailable
            ))
        ));

        state
            .apply_inbound(&packet(
                ProtocolState::Configuration,
                "tags",
                json!({
                    "tags": [{
                        "tagType": "minecraft:item",
                        "tags": [{
                            "tagName": "minecraft:beacon_payment_items",
                            "entries": [5]
                        }]
                    }]
                }),
            ))
            .unwrap();
        assert_eq!(state.quick_move_inventory_targets(1).unwrap(), vec![0]);
        let window = state.inventory().window(4).unwrap();
        assert!(window.container.rules[0].can_insert);
        assert_eq!(window.container.rules[0].max_count, 1);
        assert!(
            window.container.rules[0]
                .can_insert_stack(&crate::player::inventory::ItemStack::new(5, 1, 64))
        );
        assert!(
            !window.container.rules[0]
                .can_insert_stack(&crate::player::inventory::ItemStack::new(6, 1, 64))
        );
    }

    #[test]
    fn beacon_properties_decode_registry_id_offset_and_wait_for_all_three_values() {
        let mut state = ClientState::new();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "open_window",
                json!({
                    "windowId": 4,
                    "inventoryType": 9,
                    "windowTitle": { "text": "Beacon" }
                }),
            ))
            .unwrap();
        state
            .apply_inbound(&packet(
                ProtocolState::Play,
                "window_items",
                json!({
                    "windowId": 4,
                    "stateId": 1,
                    "items": vec![json!({ "itemCount": 0 }); 37],
                    "carriedItem": { "itemCount": 0 }
                }),
            ))
            .unwrap();
        assert_eq!(state.beacon_properties().unwrap(), None);

        for (property, value) in [(0, 4), (1, 2), (2, 0)] {
            state
                .apply_inbound(&packet(
                    ProtocolState::Play,
                    "craft_progress_bar",
                    json!({ "windowId": 4, "property": property, "value": value }),
                ))
                .unwrap();
        }
        assert_eq!(
            state.beacon_properties().unwrap(),
            Some(super::BeaconProperties {
                level: 4,
                primary_effect_id: Some(1),
                secondary_effect_id: None,
            })
        );
    }
}
