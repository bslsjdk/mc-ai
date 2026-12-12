//! Applies decoded 1.21.1 Play entity packets to the compact entity store.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use thiserror::Error;

use crate::{
    entity::{
        AttributeModifier, AttributeOperation, AttributeState, AttributeUpdate, EntityEffect,
        EntityError, EntitySpawn, EntityStore, EntityTransform, RelativeEntityMove,
    },
    player::inventory::{ItemStack, vanilla_item_max_stack_size},
};

/// ItemEntity's registry ID in the pinned Vanilla 1.21.1 / protocol 767
/// static entity-type table. Vanilla does not send this static registry in
/// Configuration, so ClientRuntime uses this only when no dynamic mapping exists.
pub const VANILLA_1_21_1_ITEM_ENTITY_TYPE_ID: i32 = 58;

/// ItemEntity inherits eight Entity tracked-data fields; its STACK field is
/// the first subclass field in the Vanilla 1.21.1 metadata table.
pub const ITEM_ENTITY_STACK_METADATA_INDEX: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityUpdate {
    Ignored,
    Spawned {
        entity_id: i32,
    },
    Moved {
        entity_id: i32,
    },
    Removed {
        count: usize,
    },
    MetadataChanged {
        entity_id: i32,
        entries: usize,
    },
    ItemStackChanged {
        entity_id: i32,
    },
    EquipmentChanged {
        entity_id: i32,
        slots: usize,
    },
    AttributesChanged {
        entity_id: i32,
        attributes: usize,
    },
    EffectChanged {
        entity_id: i32,
        effect_id: i32,
    },
    EffectRemoved {
        entity_id: i32,
        effect_id: i32,
        existed: bool,
    },
    PassengersChanged {
        vehicle_id: i32,
        passengers: usize,
    },
}

#[derive(Debug, Error)]
pub enum EntityRuntimeError {
    #[error("entity packet is missing or has invalid field {0}")]
    InvalidField(&'static str),
    #[error("entity packet value for {field} is invalid: {value}")]
    InvalidValue { field: &'static str, value: String },
    #[error(transparent)]
    Entity(#[from] EntityError),
}

#[derive(Debug, Default)]
pub struct EntityRuntime {
    store: EntityStore,
}

impl EntityRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn store(&self) -> &EntityStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut EntityStore {
        &mut self.store
    }

    pub fn apply_packet(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        self.apply_packet_with_item_entity_type(name, data, None)
    }

    /// Apply one entity packet with the ItemEntity type ID from the
    /// server-synchronized entity_type registry. Unknown registries remain
    /// fail-closed: metadata is preserved but not interpreted as an item stack.
    pub fn apply_packet_with_item_entity_type(
        &mut self,
        name: &str,
        data: &Value,
        item_entity_type_id: Option<i32>,
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        match name {
            "spawn_entity" => self.spawn(data),
            "rel_entity_move" => self.move_relative(data, None, None),
            "entity_move_look" => self.move_relative(
                data,
                Some(field_angle(data, "yaw")?),
                Some(field_angle(data, "pitch")?),
            ),
            "entity_look" => {
                let id = field_i32(data, "entityId")?;
                self.store.move_relative(
                    id,
                    RelativeEntityMove {
                        delta_x: 0,
                        delta_y: 0,
                        delta_z: 0,
                        yaw: Some(field_angle(data, "yaw")?),
                        pitch: Some(field_angle(data, "pitch")?),
                        on_ground: field_bool(data, "onGround")?,
                    },
                )?;
                Ok(EntityUpdate::Moved { entity_id: id })
            }
            "entity_teleport" => self.teleport(data),
            "entity_velocity" => self.velocity(data),
            "entity_head_rotation" => self.head_rotation(data),
            "entity_destroy" => self.destroy(data),
            "entity_metadata" => self.metadata(data, item_entity_type_id),
            "entity_equipment" => self.equipment(data),
            "entity_update_attributes" => self.attributes(data),
            "entity_effect" => self.effect(data),
            "remove_entity_effect" => self.remove_effect(data),
            "set_passengers" => self.passengers(data, &[]),
            _ => Ok(EntityUpdate::Ignored),
        }
    }

    fn spawn(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let velocity = field_object(data, "velocity")?;
        let velocity_raw = [
            field_i16(velocity, "x")?,
            field_i16(velocity, "y")?,
            field_i16(velocity, "z")?,
        ];
        let velocity = velocity_raw.map(|value| f64::from(value) / 8000.0);
        let yaw = field_angle(data, "yaw")?;
        let pitch = field_angle(data, "pitch")?;
        let head_yaw = field_angle(data, "headPitch")?;
        let spawn = EntitySpawn {
            entity_id: field_i32(data, "entityId")?,
            uuid: field_str(data, "objectUUID")?.to_owned(),
            entity_type: field_i32(data, "type")?,
            transform: EntityTransform {
                position: [
                    field_f64(data, "x")?,
                    field_f64(data, "y")?,
                    field_f64(data, "z")?,
                ],
                rotation: [
                    f32::from(yaw) * RelativeEntityMove::ANGLE_SCALE,
                    f32::from(pitch) * RelativeEntityMove::ANGLE_SCALE,
                ],
                head_yaw: f32::from(head_yaw) * RelativeEntityMove::ANGLE_SCALE,
                velocity,
                on_ground: false,
            },
            spawn_data: field_i32(data, "objectData")?,
        };
        let entity_id = spawn.entity_id;
        self.store.spawn(spawn);
        Ok(EntityUpdate::Spawned { entity_id })
    }

    fn move_relative(
        &mut self,
        data: &Value,
        yaw: Option<u8>,
        pitch: Option<u8>,
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        self.store.move_relative(
            entity_id,
            RelativeEntityMove {
                delta_x: field_i16(data, "dX")?,
                delta_y: field_i16(data, "dY")?,
                delta_z: field_i16(data, "dZ")?,
                yaw,
                pitch,
                on_ground: field_bool(data, "onGround")?,
            },
        )?;
        Ok(EntityUpdate::Moved { entity_id })
    }

    fn teleport(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        self.store.teleport(
            entity_id,
            [
                field_f64(data, "x")?,
                field_f64(data, "y")?,
                field_f64(data, "z")?,
            ],
            field_angle(data, "yaw")?,
            field_angle(data, "pitch")?,
            field_bool(data, "onGround")?,
        )?;
        Ok(EntityUpdate::Moved { entity_id })
    }

    fn velocity(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let velocity = field_object(data, "velocity")?;
        self.store.set_velocity(
            entity_id,
            [
                field_i16(velocity, "x")?,
                field_i16(velocity, "y")?,
                field_i16(velocity, "z")?,
            ],
        )?;
        Ok(EntityUpdate::Moved { entity_id })
    }

    fn head_rotation(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        self.store
            .set_head_yaw(entity_id, field_angle(data, "headYaw")?)?;
        Ok(EntityUpdate::Moved { entity_id })
    }

    fn destroy(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let ids = data
            .get("entityIds")
            .and_then(Value::as_array)
            .ok_or(EntityRuntimeError::InvalidField("entityIds"))?;
        let mut removed = 0;
        for value in ids {
            let id = value
                .as_i64()
                .and_then(|number| i32::try_from(number).ok())
                .ok_or_else(|| EntityRuntimeError::InvalidValue {
                    field: "entityIds[]",
                    value: value.to_string(),
                })?;
            removed += usize::from(self.store.remove(id).is_some());
        }
        Ok(EntityUpdate::Removed { count: removed })
    }

    fn metadata(
        &mut self,
        data: &Value,
        item_entity_type_id: Option<i32>,
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let metadata = data
            .get("metadata")
            .and_then(Value::as_array)
            .ok_or(EntityRuntimeError::InvalidField("metadata"))?;
        let updates = metadata
            .iter()
            .map(|entry| {
                let key = entry
                    .get("key")
                    .and_then(Value::as_u64)
                    .and_then(|value| u8::try_from(value).ok())
                    .ok_or(EntityRuntimeError::InvalidField("metadata[].key"))?;
                let value = entry
                    .get("value")
                    .cloned()
                    .ok_or(EntityRuntimeError::InvalidField("metadata[].value"))?;
                Ok((key, value))
            })
            .collect::<Result<Vec<_>, EntityRuntimeError>>()?;
        let entries = updates.len();
        let tracked_item_stack = if item_entity_type_id.is_some_and(|item_type_id| {
            self.store
                .get(entity_id)
                .is_some_and(|entity| entity.entity_type == item_type_id)
        }) {
            metadata
                .iter()
                .find(|entry| {
                    entry
                        .get("key")
                        .and_then(Value::as_u64)
                        .is_some_and(|key| key == u64::from(ITEM_ENTITY_STACK_METADATA_INDEX))
                        && entry.get("type").and_then(Value::as_str) == Some("item_stack")
                })
                .map(|entry| {
                    let value = entry
                        .get("value")
                        .ok_or(EntityRuntimeError::InvalidField("metadata[].value"))?;
                    parse_item_stack(value)
                })
                .transpose()?
        } else {
            None
        };
        self.store.apply_metadata(entity_id, updates)?;
        if let Some(stack) = tracked_item_stack {
            self.store.set_item_stack(entity_id, stack)?;
            Ok(EntityUpdate::ItemStackChanged { entity_id })
        } else {
            Ok(EntityUpdate::MetadataChanged { entity_id, entries })
        }
    }

    fn equipment(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let entries = data
            .get("equipments")
            .and_then(Value::as_array)
            .ok_or(EntityRuntimeError::InvalidField("equipments"))?;
        let mut updates = Vec::with_capacity(entries.len());
        for entry in entries {
            let slot = field_i8(entry, "slot")?;
            let stack = parse_item_stack(
                entry
                    .get("item")
                    .ok_or(EntityRuntimeError::InvalidField("equipments[].item"))?,
            )?;
            updates.push((slot, stack));
        }
        for (slot, stack) in &updates {
            self.store.set_equipment(entity_id, *slot, stack.clone())?;
        }
        Ok(EntityUpdate::EquipmentChanged {
            entity_id,
            slots: updates.len(),
        })
    }

    fn attributes(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let (entity_id, updates) = Self::decode_attribute_updates(data)?;
        let count = updates.len();
        self.store.apply_attributes(entity_id, updates)?;
        Ok(EntityUpdate::AttributesChanged {
            entity_id,
            attributes: count,
        })
    }

    /// Decode an Update Attributes packet without deciding which entity owns it.
    ///
    /// ClientState uses this parser for the locally controlled player too,
    /// keeping protocol decoding identical for local and remote entities.
    pub fn decode_attribute_updates(
        data: &Value,
    ) -> Result<(i32, Vec<AttributeUpdate>), EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let properties = data
            .get("properties")
            .and_then(Value::as_array)
            .ok_or(EntityRuntimeError::InvalidField("properties"))?;
        let mut updates = Vec::with_capacity(properties.len());
        for property in properties {
            let key = field_str(property, "key")?;
            let Some(attribute_id) = attribute_id(key) else {
                // Preserve forward compatibility when a server adds a new
                // attribute before this client's protocol data is updated.
                continue;
            };
            let modifiers = property
                .get("modifiers")
                .and_then(Value::as_array)
                .ok_or(EntityRuntimeError::InvalidField("properties[].modifiers"))?
                .iter()
                .map(|modifier| {
                    let operation_id = i32::from(field_i8(modifier, "operation")?);
                    let operation = AttributeOperation::from_protocol_id(operation_id).ok_or(
                        EntityRuntimeError::InvalidValue {
                            field: "modifiers[].operation",
                            value: operation_id.to_string(),
                        },
                    )?;
                    Ok(AttributeModifier {
                        id: field_str(modifier, "uuid")?.to_owned(),
                        amount: field_f64(modifier, "amount")?,
                        operation,
                    })
                })
                .collect::<Result<Vec<_>, EntityRuntimeError>>()?;
            updates.push(AttributeUpdate {
                attribute_id,
                state: AttributeState {
                    base: field_f64(property, "value")?,
                    modifiers,
                },
            });
        }
        Ok((entity_id, updates))
    }

    fn effect(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let flags = field_u8(data, "flags")?;
        let effect_id = field_i32(data, "effectId")?;
        self.store.set_effect(
            entity_id,
            EntityEffect {
                effect_id,
                amplifier: field_i32(data, "amplifier")?,
                duration_ticks: field_i32(data, "duration")?,
                ambient: flags & 0x01 != 0,
                show_particles: flags & 0x02 != 0,
                show_icon: flags & 0x04 != 0,
            },
        )?;
        Ok(EntityUpdate::EffectChanged {
            entity_id,
            effect_id,
        })
    }

    fn remove_effect(&mut self, data: &Value) -> Result<EntityUpdate, EntityRuntimeError> {
        let entity_id = field_i32(data, "entityId")?;
        let effect_id = field_i32(data, "effectId")?;
        let existed = self.store.remove_effect(entity_id, effect_id)?;
        Ok(EntityUpdate::EffectRemoved {
            entity_id,
            effect_id,
            existed,
        })
    }

    /// Apply Set Passengers while allowing explicitly external passenger IDs.
    /// ClientState uses this for its locally controlled player, which is tracked
    /// by PlayerState rather than duplicated in EntityStore.
    pub fn apply_set_passengers_with_external(
        &mut self,
        data: &Value,
        external_passenger_ids: &[i32],
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        self.passengers(data, external_passenger_ids)
    }

    fn passengers(
        &mut self,
        data: &Value,
        external_passenger_ids: &[i32],
    ) -> Result<EntityUpdate, EntityRuntimeError> {
        let vehicle_id = field_i32(data, "entityId")?;
        let passenger_ids = data
            .get("passengers")
            .and_then(Value::as_array)
            .ok_or(EntityRuntimeError::InvalidField("passengers"))?
            .iter()
            .map(|value| {
                value
                    .as_i64()
                    .and_then(|number| i32::try_from(number).ok())
                    .ok_or_else(|| EntityRuntimeError::InvalidValue {
                        field: "passengers[]",
                        value: value.to_string(),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let count = passenger_ids.len();
        self.store.set_passengers_with_external(
            vehicle_id,
            passenger_ids,
            external_passenger_ids,
        )?;
        Ok(EntityUpdate::PassengersChanged {
            vehicle_id,
            passengers: count,
        })
    }
}

fn parse_item_stack(value: &Value) -> Result<ItemStack, EntityRuntimeError> {
    let count = field_i32(value, "itemCount")?;
    if count <= 0 {
        return Ok(ItemStack::empty());
    }
    let item_id = field_i32(value, "itemId")?;
    let components = value
        .get("components")
        .and_then(Value::as_array)
        .ok_or(EntityRuntimeError::InvalidField("item.components"))?;
    let removed = value
        .get("removeComponents")
        .and_then(Value::as_array)
        .ok_or(EntityRuntimeError::InvalidField("item.removeComponents"))?;
    let mut added_components = BTreeMap::new();
    let mut removed_components = BTreeSet::new();
    let mut max_count = vanilla_item_max_stack_size(item_id);
    for component in components {
        let name = field_str(component, "type")?.to_owned();
        let data = component
            .get("data")
            .cloned()
            .ok_or(EntityRuntimeError::InvalidField("item.components[].data"))?;
        if name == "max_stack_size"
            && let Some(value) = data.as_i64().and_then(|raw| i32::try_from(raw).ok())
        {
            max_count = value.max(1);
        }
        added_components.insert(name, data);
    }
    for component in removed {
        removed_components.insert(field_str(component, "type")?.to_owned());
    }
    Ok(ItemStack {
        item_id,
        count,
        max_count,
        added_components,
        removed_components,
    })
}

fn attribute_id(key: &str) -> Option<i32> {
    Some(match key {
        "generic.armor" => 0,
        "generic.armor_toughness" => 1,
        "generic.attack_damage" => 2,
        "generic.attack_knockback" => 3,
        "generic.attack_speed" => 4,
        "player.block_break_speed" => 5,
        "player.block_interaction_range" => 6,
        "generic.burning_time" => 7,
        "generic.explosion_knockback_resistance" => 8,
        "player.entity_interaction_range" => 9,
        "generic.fall_damage_multiplier" => 10,
        "generic.flying_speed" => 11,
        "generic.follow_range" => 12,
        "generic.gravity" => 13,
        "generic.jump_strength" => 14,
        "generic.knockback_resistance" => 15,
        "generic.luck" => 16,
        "generic.max_absorption" => 17,
        "generic.max_health" => 18,
        "player.mining_efficiency" => 19,
        "generic.movement_efficiency" => 20,
        "generic.movement_speed" => 21,
        "generic.oxygen_bonus" => 22,
        "generic.safe_fall_distance" => 23,
        "generic.scale" => 24,
        "player.sneaking_speed" => 25,
        "zombie.spawn_reinforcements" => 26,
        "generic.step_height" => 27,
        "player.submerged_mining_speed" => 28,
        "player.sweeping_damage_ratio" => 29,
        "generic.water_movement_efficiency" => 30,
        _ => return None,
    })
}

fn field_object<'a>(
    value: &'a Value,
    field: &'static str,
) -> Result<&'a Value, EntityRuntimeError> {
    value
        .get(field)
        .filter(|entry| entry.is_object())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_str<'a>(value: &'a Value, field: &'static str) -> Result<&'a str, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_i32(value: &Value, field: &'static str) -> Result<i32, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_i64)
        .and_then(|raw| i32::try_from(raw).ok())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_i16(value: &Value, field: &'static str) -> Result<i16, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_i64)
        .and_then(|raw| i16::try_from(raw).ok())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_i8(value: &Value, field: &'static str) -> Result<i8, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_i64)
        .and_then(|raw| i8::try_from(raw).ok())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_u8(value: &Value, field: &'static str) -> Result<u8, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|raw| u8::try_from(raw).ok())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_angle(value: &Value, field: &'static str) -> Result<u8, EntityRuntimeError> {
    let signed = field_i8(value, field)?;
    Ok(signed as u8)
}

fn field_bool(value: &Value, field: &'static str) -> Result<bool, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_bool)
        .ok_or(EntityRuntimeError::InvalidField(field))
}

fn field_f64(value: &Value, field: &'static str) -> Result<f64, EntityRuntimeError> {
    value
        .get(field)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .ok_or(EntityRuntimeError::InvalidField(field))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{EntityRuntime, EntityUpdate, ITEM_ENTITY_STACK_METADATA_INDEX};

    fn spawn_packet() -> serde_json::Value {
        json!({
            "entityId": 42,
            "objectUUID": "00000000-0000-0000-0000-000000000042",
            "type": 2,
            "x": 10.0,
            "y": 64.0,
            "z": -3.0,
            "pitch": 0,
            "yaw": 64,
            "headPitch": 32,
            "objectData": 0,
            "velocity": { "x": 8000, "y": -4000, "z": 0 }
        })
    }

    #[test]
    fn decoded_entity_item_stacks_use_vanilla_intrinsic_max_count() {
        let stack = super::parse_item_stack(&json!({
            "itemCount": 1,
            "itemId": 838,
            "components": [],
            "removeComponents": []
        }))
        .unwrap();
        assert_eq!(stack.item_id, 838);
        assert_eq!(stack.max_count, 1);
    }

    #[test]
    fn item_entity_stack_metadata_is_decoded_only_for_synchronized_item_type() {
        let mut runtime = EntityRuntime::new();
        let mut spawn = spawn_packet();
        spawn["type"] = json!(501);
        runtime.apply_packet("spawn_entity", &spawn).unwrap();

        let stack = json!({
            "itemCount": 3,
            "itemId": 42,
            "components": [
                { "type": "max_stack_size", "data": 16 },
                { "type": "custom_name", "data": { "text": "Tagged drop" } }
            ],
            "removeComponents": []
        });
        let metadata = json!({
            "entityId": 42,
            "metadata": [{
                "key": ITEM_ENTITY_STACK_METADATA_INDEX,
                "type": "item_stack",
                "value": stack
            }]
        });
        runtime
            .apply_packet_with_item_entity_type("entity_metadata", &metadata, Some(501))
            .unwrap();

        let entity = runtime.store().get(42).unwrap();
        let tracked = entity.item_stack.as_ref().unwrap();
        assert_eq!(tracked.item_id, 42);
        assert_eq!(tracked.count, 3);
        assert_eq!(tracked.max_count, 16);
        assert_eq!(
            tracked.added_components.get("custom_name"),
            Some(&json!({ "text": "Tagged drop" }))
        );

        // The same metadata index is just an opaque metadata value on every
        // other entity type; never infer a dropped stack from the index alone.
        let mut non_item_runtime = EntityRuntime::new();
        non_item_runtime
            .apply_packet("spawn_entity", &spawn_packet())
            .unwrap();
        non_item_runtime
            .apply_packet_with_item_entity_type(
                "entity_metadata",
                &json!({
                    "entityId": 42,
                    "metadata": [{
                        "key": ITEM_ENTITY_STACK_METADATA_INDEX,
                        "type": "item_stack",
                "value": stack
                    }]
                }),
                Some(501),
            )
            .unwrap();
        assert!(
            non_item_runtime
                .store()
                .get(42)
                .unwrap()
                .item_stack
                .is_none()
        );
    }

    #[test]
    fn spawn_move_and_teleport_update_entity_transform() {
        let mut runtime = EntityRuntime::new();
        assert_eq!(
            runtime
                .apply_packet("spawn_entity", &spawn_packet())
                .unwrap(),
            EntityUpdate::Spawned { entity_id: 42 }
        );
        let spawned = runtime.store().get(42).unwrap();
        assert_eq!(spawned.uuid, "00000000-0000-0000-0000-000000000042");
        assert_eq!(spawned.transform.position, [10.0, 64.0, -3.0]);
        assert_eq!(spawned.transform.velocity, [1.0, -0.5, 0.0]);
        assert_eq!(spawned.transform.rotation[0], 90.0);
        assert_eq!(spawned.transform.head_yaw, 45.0);

        runtime
            .apply_packet(
                "rel_entity_move",
                &json!({
                    "entityId": 42,
                    "dX": 4096,
                    "dY": -2048,
                    "dZ": 0,
                    "onGround": true
                }),
            )
            .unwrap();
        assert_eq!(
            runtime.store().get(42).unwrap().transform.position,
            [11.0, 63.5, -3.0]
        );

        runtime
            .apply_packet(
                "entity_teleport",
                &json!({
                    "entityId": 42,
                    "x": 1.25,
                    "y": 70.0,
                    "z": 9.5,
                    "yaw": -64,
                    "pitch": 32,
                    "onGround": false
                }),
            )
            .unwrap();
        assert_eq!(
            runtime.store().get(42).unwrap().transform.position,
            [1.25, 70.0, 9.5]
        );
        assert_eq!(
            runtime.store().get(42).unwrap().transform.rotation[0],
            270.0
        );
    }

    #[test]
    fn metadata_equipment_attributes_effects_and_passengers_are_applied() {
        let mut runtime = EntityRuntime::new();
        runtime
            .apply_packet("spawn_entity", &spawn_packet())
            .unwrap();
        runtime
            .apply_packet(
                "entity_metadata",
                &json!({
                    "entityId": 42,
                    "metadata": [
                        { "key": 0, "type": "byte", "value": 3 },
                        { "key": 2, "type": "optional_component", "value": null }
                    ]
                }),
            )
            .unwrap();
        assert_eq!(
            runtime.store().get(42).unwrap().metadata.get(&0),
            Some(&json!(3))
        );

        runtime
            .apply_packet(
                "entity_equipment",
                &json!({
                    "entityId": 42,
                    "equipments": [{
                        "slot": 0,
                        "item": {
                            "itemCount": 1,
                            "itemId": 5,
                            "components": [{ "type": "max_stack_size", "data": 16 }],
                            "removeComponents": []
                        }
                    }]
                }),
            )
            .unwrap();
        let item = runtime.store().get(42).unwrap().equipment.get(&0).unwrap();
        assert_eq!(item.item_id, 5);
        assert_eq!(item.max_count, 16);

        runtime
            .apply_packet(
                "entity_update_attributes",
                &json!({
                    "entityId": 42,
                    "properties": [{
                        "key": "generic.max_health",
                        "value": 20.0,
                        "modifiers": [{
                            "uuid": "sample",
                            "amount": 0.5,
                            "operation": 2
                        }]
                    }]
                }),
            )
            .unwrap();
        let health = runtime
            .store()
            .get(42)
            .unwrap()
            .attributes
            .get(&18)
            .unwrap();
        assert_eq!(health.value(), 30.0);

        runtime
            .apply_packet(
                "entity_effect",
                &json!({
                    "entityId": 42,
                    "effectId": 1,
                    "amplifier": 2,
                    "duration": 100,
                    "flags": 7
                }),
            )
            .unwrap();
        let effect = runtime.store().get(42).unwrap().effects.get(&1).unwrap();
        assert!(effect.ambient && effect.show_particles && effect.show_icon);

        runtime
            .apply_packet(
                "set_passengers",
                &json!({
                    "entityId": 42,
                    "passengers": [43]
                }),
            )
            .unwrap_err(); // Unknown passenger IDs must not create phantom entities.
    }

    #[test]
    fn set_passengers_accepts_only_explicit_external_passenger_ids() {
        let mut runtime = EntityRuntime::new();
        runtime
            .apply_packet("spawn_entity", &spawn_packet())
            .unwrap();

        assert_eq!(
            runtime
                .apply_set_passengers_with_external(
                    &json!({ "entityId": 42, "passengers": [7] }),
                    &[7],
                )
                .unwrap(),
            EntityUpdate::PassengersChanged {
                vehicle_id: 42,
                passengers: 1
            }
        );
        assert_eq!(runtime.store().get(42).unwrap().passengers, vec![7]);
        assert!(runtime.store().get(7).is_none());
        assert!(
            runtime
                .apply_set_passengers_with_external(
                    &json!({ "entityId": 42, "passengers": [8] }),
                    &[7],
                )
                .is_err()
        );
    }

    #[test]
    fn entity_destroy_removes_entities_and_unknown_packets_are_ignored() {
        let mut runtime = EntityRuntime::new();
        runtime
            .apply_packet("spawn_entity", &spawn_packet())
            .unwrap();
        assert_eq!(
            runtime
                .apply_packet("entity_destroy", &json!({"entityIds": [42, 99]}))
                .unwrap(),
            EntityUpdate::Removed { count: 1 }
        );
        assert!(runtime.store().is_empty());
        assert_eq!(
            runtime
                .apply_packet("future_entity_packet", &json!({}))
                .unwrap(),
            EntityUpdate::Ignored
        );
    }
}
