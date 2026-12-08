//! Unified client-side state fed by decoded Minecraft packets.

use serde_json::Value;
use thiserror::Error;

use crate::{
    entity_runtime::{EntityRuntime, EntityRuntimeError, EntityUpdate},
    net::InboundPacket,
    protocol::schema::ProtocolState,
    world::runtime::{ClientWorld, ClientWorldError, WorldUpdate},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientUpdate {
    Ignored,
    RegistryUpdated { is_dimension_registry: bool },
    TagsUpdated,
    FeatureFlagsUpdated,
    PlayerJoined { entity_id: i32, dimension_id: i32 },
    World(WorldUpdate),
    Entity(EntityUpdate),
}

#[derive(Debug, Error)]
pub enum ClientStateError {
    #[error("Join Game packet is missing a valid player entity ID")]
    InvalidPlayerEntityId,
    #[error(transparent)]
    World(#[from] ClientWorldError),
    #[error(transparent)]
    Entity(#[from] EntityRuntimeError),
}

/// Long-lived state snapshot for one connected Minecraft client.
///
/// Network framing and protocol phase transitions remain in the connection
/// object; this type owns the decoded game state consumed by agent logic.
#[derive(Debug, Default)]
pub struct ClientState {
    world: ClientWorld,
    entities: EntityRuntime,
    player_entity_id: Option<i32>,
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
                    self.player_entity_id = Some(entity_id);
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
                    }
                    return Ok(ClientUpdate::World(world_update));
                }

                let entity_update = self.entities.apply_packet(name, data)?;
                if entity_update != EntityUpdate::Ignored {
                    return Ok(ClientUpdate::Entity(entity_update));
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

    pub fn player_entity_id(&self) -> Option<i32> {
        self.player_entity_id
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use serde_json::{Value, json};

    use super::{ClientState, ClientUpdate, WorldUpdate};
    use crate::{
        entity_runtime::EntityUpdate, net::InboundPacket, protocol::schema::ProtocolState,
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
                "worldState": { "dimension": 0 }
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
            json!({ "worldState": { "dimension": 0 } }),
        );
        assert_eq!(
            state.apply_inbound(&respawn).unwrap(),
            ClientUpdate::World(WorldUpdate::DimensionChanged { dimension_id: 0 })
        );
        assert!(state.entities().store().is_empty());
        // Respawn does not change the connection's local player entity ID.
        assert_eq!(state.player_entity_id(), Some(7));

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
}
