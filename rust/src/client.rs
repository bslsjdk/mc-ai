//! Unified client-side state fed by decoded Minecraft packets.

use serde_json::Value;
use thiserror::Error;

use crate::{
    entity_runtime::{EntityRuntime, EntityRuntimeError, EntityUpdate},
    net::InboundPacket,
    player::{
        inventory_runtime::{InventoryRuntime, InventoryRuntimeError, InventoryUpdate},
        state::{PlayerState, PlayerStateError, PlayerUpdate},
    },
    protocol::schema::ProtocolState,
    recipe_runtime::{RecipeRuntime, RecipeRuntimeError},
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
                        "entity_metadata" => {
                            let player_update = self.player.apply_entity_metadata(data)?;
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

                let entity_update = self.entities.apply_packet(name, data)?;
                if entity_update != EntityUpdate::Ignored {
                    return Ok(ClientUpdate::Entity(entity_update));
                }

                let player_update = self.player.apply_packet(name, data)?;
                if player_update != PlayerUpdate::Ignored {
                    return Ok(ClientUpdate::Player(player_update));
                }

                if name == "declare_recipes" {
                    let cooking_recipes = self.recipes.apply_declare_recipes(data)?;
                    return Ok(ClientUpdate::RecipesUpdated { cooking_recipes });
                }

                let inventory_update = self.inventory.apply_packet(name, data)?;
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
            inventory_runtime::InventoryUpdate,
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
}
