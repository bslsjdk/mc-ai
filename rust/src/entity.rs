//! Client-side entity state tracked from vanilla 1.21.1 Play packets.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use thiserror::Error;

use crate::player::inventory::ItemStack;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityTransform {
    pub position: [f64; 3],
    pub rotation: [f32; 2],
    pub head_yaw: f32,
    pub velocity: [f64; 3],
    pub on_ground: bool,
}

impl Default for EntityTransform {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            rotation: [0.0; 2],
            head_yaw: 0.0,
            velocity: [0.0; 3],
            on_ground: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntitySpawn {
    pub entity_id: i32,
    pub uuid: String,
    pub entity_type: i32,
    pub transform: EntityTransform,
    pub spawn_data: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeOperation {
    AddValue,
    AddMultipliedBase,
    AddMultipliedTotal,
}

impl AttributeOperation {
    pub fn from_protocol_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::AddValue),
            1 => Some(Self::AddMultipliedBase),
            2 => Some(Self::AddMultipliedTotal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeModifier {
    pub id: String,
    pub amount: f64,
    pub operation: AttributeOperation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeState {
    pub base: f64,
    pub modifiers: Vec<AttributeModifier>,
}

impl AttributeState {
    pub fn value(&self) -> f64 {
        let additive: f64 = self
            .modifiers
            .iter()
            .filter(|modifier| modifier.operation == AttributeOperation::AddValue)
            .map(|modifier| modifier.amount)
            .sum();
        let multiplied_base: f64 = self
            .modifiers
            .iter()
            .filter(|modifier| modifier.operation == AttributeOperation::AddMultipliedBase)
            .map(|modifier| modifier.amount)
            .sum();
        let multiplied_total = self
            .modifiers
            .iter()
            .filter(|modifier| modifier.operation == AttributeOperation::AddMultipliedTotal)
            .fold(1.0, |scale, modifier| scale * (1.0 + modifier.amount));
        (self.base + additive) * (1.0 + multiplied_base) * multiplied_total
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeUpdate {
    pub attribute_id: i32,
    pub state: AttributeState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityEffect {
    pub effect_id: i32,
    pub amplifier: i32,
    pub duration_ticks: i32,
    pub ambient: bool,
    pub show_particles: bool,
    pub show_icon: bool,
}

#[derive(Debug, Clone)]
pub struct EntityState {
    pub entity_id: i32,
    pub uuid: String,
    pub entity_type: i32,
    pub transform: EntityTransform,
    pub spawn_data: i32,
    pub metadata: BTreeMap<u8, Value>,
    /// Decoded tracked stack for ItemEntity; None for other entity types or
    /// until the server sends the ItemEntity STACK metadata field.
    pub item_stack: Option<ItemStack>,
    pub equipment: BTreeMap<i8, ItemStack>,
    pub attributes: HashMap<i32, AttributeState>,
    pub effects: HashMap<i32, EntityEffect>,
    pub passengers: Vec<i32>,
    pub vehicle: Option<i32>,
}

impl From<EntitySpawn> for EntityState {
    fn from(spawn: EntitySpawn) -> Self {
        Self {
            entity_id: spawn.entity_id,
            uuid: spawn.uuid,
            entity_type: spawn.entity_type,
            transform: spawn.transform,
            spawn_data: spawn.spawn_data,
            metadata: BTreeMap::new(),
            item_stack: None,
            equipment: BTreeMap::new(),
            attributes: HashMap::new(),
            effects: HashMap::new(),
            passengers: Vec::new(),
            vehicle: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativeEntityMove {
    pub delta_x: i16,
    pub delta_y: i16,
    pub delta_z: i16,
    pub yaw: Option<u8>,
    pub pitch: Option<u8>,
    pub on_ground: bool,
}

impl RelativeEntityMove {
    pub const POSITION_SCALE: f64 = 1.0 / 4096.0;
    pub const ANGLE_SCALE: f32 = 360.0 / 256.0;
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EntityError {
    #[error("entity {0} does not exist")]
    MissingEntity(i32),
    #[error("entity {0} cannot ride itself")]
    SelfPassenger(i32),
    #[error("passenger relation would create a cycle")]
    PassengerCycle,
}

#[derive(Debug, Default)]
pub struct EntityStore {
    entities: HashMap<i32, EntityState>,
}

impl EntityStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(&mut self, spawn: EntitySpawn) -> Option<EntityState> {
        self.entities
            .insert(spawn.entity_id, EntityState::from(spawn))
    }

    pub fn get(&self, entity_id: i32) -> Option<&EntityState> {
        self.entities.get(&entity_id)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Iterate every tracked entity. Read-only snapshot source for observers
    /// such as the agent's `observe_entities` tool; callers decide which fields
    /// to surface and how to project them relative to the local player.
    pub fn iter(&self) -> impl Iterator<Item = &EntityState> {
        self.entities.values()
    }

    pub fn remove(&mut self, entity_id: i32) -> Option<EntityState> {
        let removed = self.entities.remove(&entity_id)?;
        if let Some(vehicle_id) = removed.vehicle
            && let Some(vehicle) = self.entities.get_mut(&vehicle_id)
        {
            vehicle.passengers.retain(|id| *id != entity_id);
        }
        for passenger_id in &removed.passengers {
            if let Some(passenger) = self.entities.get_mut(passenger_id)
                && passenger.vehicle == Some(entity_id)
            {
                passenger.vehicle = None;
            }
        }
        Some(removed)
    }

    /// Apply relative movement: signed deltas use 1/4096 block units.
    pub fn move_relative(
        &mut self,
        entity_id: i32,
        movement: RelativeEntityMove,
    ) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        let transform = &mut entity.transform;
        transform.position[0] += f64::from(movement.delta_x) * RelativeEntityMove::POSITION_SCALE;
        transform.position[1] += f64::from(movement.delta_y) * RelativeEntityMove::POSITION_SCALE;
        transform.position[2] += f64::from(movement.delta_z) * RelativeEntityMove::POSITION_SCALE;
        if let Some(yaw) = movement.yaw {
            transform.rotation[0] = f32::from(yaw) * RelativeEntityMove::ANGLE_SCALE;
        }
        if let Some(pitch) = movement.pitch {
            transform.rotation[1] = f32::from(pitch) * RelativeEntityMove::ANGLE_SCALE;
        }
        transform.on_ground = movement.on_ground;
        Ok(())
    }

    /// Apply absolute Teleport Entity coordinates and angle bytes.
    pub fn teleport(
        &mut self,
        entity_id: i32,
        position: [f64; 3],
        yaw: u8,
        pitch: u8,
        on_ground: bool,
    ) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        entity.transform.position = position;
        entity.transform.rotation = [
            f32::from(yaw) * RelativeEntityMove::ANGLE_SCALE,
            f32::from(pitch) * RelativeEntityMove::ANGLE_SCALE,
        ];
        entity.transform.on_ground = on_ground;
        Ok(())
    }

    /// Entity velocity shorts use units of 1/8000 blocks per tick.
    pub fn set_velocity(&mut self, entity_id: i32, velocity: [i16; 3]) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        entity.transform.velocity = velocity.map(|value| f64::from(value) / 8000.0);
        Ok(())
    }

    pub fn set_head_yaw(&mut self, entity_id: i32, yaw: u8) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        entity.transform.head_yaw = f32::from(yaw) * RelativeEntityMove::ANGLE_SCALE;
        Ok(())
    }

    pub fn apply_metadata(
        &mut self,
        entity_id: i32,
        updates: impl IntoIterator<Item = (u8, Value)>,
    ) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        for (key, value) in updates {
            entity.metadata.insert(key, value);
        }
        Ok(())
    }

    pub fn set_item_stack(&mut self, entity_id: i32, stack: ItemStack) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        entity.item_stack = Some(stack);
        Ok(())
    }

    pub fn set_equipment(
        &mut self,
        entity_id: i32,
        slot: i8,
        stack: ItemStack,
    ) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        if stack.is_empty() {
            entity.equipment.remove(&slot);
        } else {
            entity.equipment.insert(slot, stack);
        }
        Ok(())
    }

    pub fn apply_attributes(
        &mut self,
        entity_id: i32,
        updates: impl IntoIterator<Item = AttributeUpdate>,
    ) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        for update in updates {
            entity.attributes.insert(update.attribute_id, update.state);
        }
        Ok(())
    }

    pub fn set_effect(&mut self, entity_id: i32, effect: EntityEffect) -> Result<(), EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        entity.effects.insert(effect.effect_id, effect);
        Ok(())
    }

    pub fn remove_effect(&mut self, entity_id: i32, effect_id: i32) -> Result<bool, EntityError> {
        let entity = self
            .entities
            .get_mut(&entity_id)
            .ok_or(EntityError::MissingEntity(entity_id))?;
        Ok(entity.effects.remove(&effect_id).is_some())
    }

    /// Replace a vehicle passenger list and maintain inverse vehicle links.
    /// Unknown passengers are rejected unless explicitly represented by an
    /// external owner (for example, the local player tracked in PlayerState).
    pub fn set_passengers(
        &mut self,
        vehicle_id: i32,
        passenger_ids: Vec<i32>,
    ) -> Result<(), EntityError> {
        self.set_passengers_with_external(vehicle_id, passenger_ids, &[])
    }

    pub fn set_passengers_with_external(
        &mut self,
        vehicle_id: i32,
        passenger_ids: Vec<i32>,
        external_passenger_ids: &[i32],
    ) -> Result<(), EntityError> {
        if passenger_ids.contains(&vehicle_id) {
            return Err(EntityError::SelfPassenger(vehicle_id));
        }
        if !self.entities.contains_key(&vehicle_id) {
            return Err(EntityError::MissingEntity(vehicle_id));
        }
        for passenger_id in &passenger_ids {
            let is_tracked = self.entities.contains_key(passenger_id);
            let is_external = external_passenger_ids.contains(passenger_id);
            if !is_tracked && !is_external {
                return Err(EntityError::MissingEntity(*passenger_id));
            }
            if is_tracked && self.would_create_passenger_cycle(vehicle_id, *passenger_id) {
                return Err(EntityError::PassengerCycle);
            }
        }

        let previous = self
            .entities
            .get(&vehicle_id)
            .expect("checked vehicle")
            .passengers
            .clone();
        for passenger_id in previous {
            if let Some(passenger) = self.entities.get_mut(&passenger_id)
                && passenger.vehicle == Some(vehicle_id)
            {
                passenger.vehicle = None;
            }
        }

        self.entities
            .get_mut(&vehicle_id)
            .expect("checked vehicle")
            .passengers = passenger_ids.clone();

        for passenger_id in passenger_ids {
            // External passengers (the local player) are linked in PlayerState;
            // they remain in the vehicle's authoritative passenger list but do
            // not have a duplicate EntityState in the remote-entity store.
            let Some(passenger) = self.entities.get(&passenger_id) else {
                continue;
            };
            let old_vehicle = passenger.vehicle;
            if let Some(old_vehicle) = old_vehicle
                && old_vehicle != vehicle_id
                && let Some(old) = self.entities.get_mut(&old_vehicle)
            {
                old.passengers.retain(|id| *id != passenger_id);
            }
            self.entities
                .get_mut(&passenger_id)
                .expect("checked passenger")
                .vehicle = Some(vehicle_id);
        }
        Ok(())
    }

    fn would_create_passenger_cycle(&self, vehicle_id: i32, passenger_id: i32) -> bool {
        let mut current = Some(vehicle_id);
        while let Some(id) = current {
            if id == passenger_id {
                return true;
            }
            current = self.entities.get(&id).and_then(|entity| entity.vehicle);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        AttributeModifier, AttributeOperation, AttributeState, AttributeUpdate, EntityEffect,
        EntitySpawn, EntityStore, EntityTransform, RelativeEntityMove,
    };
    use crate::player::inventory::ItemStack;

    fn spawn(id: i32, position: [f64; 3]) -> EntitySpawn {
        EntitySpawn {
            entity_id: id,
            uuid: format!("00000000-0000-0000-0000-{id:012x}"),
            entity_type: 1,
            transform: EntityTransform {
                position,
                ..EntityTransform::default()
            },
            spawn_data: 0,
        }
    }

    #[test]
    fn relative_move_uses_vanilla_position_and_angle_scales() {
        let mut entities = EntityStore::new();
        entities.spawn(spawn(1, [10.0, 64.0, -5.0]));
        entities
            .move_relative(
                1,
                RelativeEntityMove {
                    delta_x: 2048,
                    delta_y: -4096,
                    delta_z: 1024,
                    yaw: Some(64),
                    pitch: Some(32),
                    on_ground: true,
                },
            )
            .unwrap();
        let entity = entities.get(1).unwrap();
        assert_eq!(entity.transform.position, [10.5, 63.0, -4.75]);
        assert_eq!(entity.transform.rotation, [90.0, 45.0]);
        assert!(entity.transform.on_ground);
    }

    #[test]
    fn teleport_and_velocity_use_different_vanilla_scales() {
        let mut entities = EntityStore::new();
        entities.spawn(spawn(1, [0.0; 3]));
        entities
            .teleport(1, [12.5, 70.0, -3.0], 64, 128, false)
            .unwrap();
        entities.set_velocity(1, [8000, -4000, 2000]).unwrap();
        let entity = entities.get(1).unwrap();
        assert_eq!(entity.transform.position, [12.5, 70.0, -3.0]);
        assert_eq!(entity.transform.rotation, [90.0, 180.0]);
        assert_eq!(entity.transform.velocity, [1.0, -0.5, 0.25]);
    }

    #[test]
    fn metadata_equipment_attributes_and_effects_are_incremental() {
        let mut entities = EntityStore::new();
        entities.spawn(spawn(1, [0.0; 3]));
        entities
            .apply_metadata(1, [(0, json!(true)), (6, json!(20))])
            .unwrap();
        entities
            .set_equipment(1, 0, ItemStack::new(5, 1, 64))
            .unwrap();
        entities
            .apply_attributes(
                1,
                [AttributeUpdate {
                    attribute_id: 2,
                    state: AttributeState {
                        base: 10.0,
                        modifiers: vec![
                            AttributeModifier {
                                id: "flat".into(),
                                amount: 2.0,
                                operation: AttributeOperation::AddValue,
                            },
                            AttributeModifier {
                                id: "scale".into(),
                                amount: 0.5,
                                operation: AttributeOperation::AddMultipliedTotal,
                            },
                        ],
                    },
                }],
            )
            .unwrap();
        entities
            .set_effect(
                1,
                EntityEffect {
                    effect_id: 3,
                    amplifier: 1,
                    duration_ticks: 100,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                },
            )
            .unwrap();
        let entity = entities.get(1).unwrap();
        assert_eq!(entity.metadata.get(&6), Some(&json!(20)));
        assert_eq!(entity.equipment.get(&0).unwrap().item_id, 5);
        assert_eq!(entity.attributes.get(&2).unwrap().value(), 18.0);
        assert_eq!(entity.effects.get(&3).unwrap().amplifier, 1);
    }

    #[test]
    fn passenger_links_are_bidirectional_and_cleaned_on_removal() {
        let mut entities = EntityStore::new();
        for id in 1..=3 {
            entities.spawn(spawn(id, [0.0; 3]));
        }
        entities.set_passengers(1, vec![2, 3]).unwrap();
        assert_eq!(entities.get(2).unwrap().vehicle, Some(1));
        assert_eq!(entities.get(1).unwrap().passengers, vec![2, 3]);
        entities.set_passengers(1, vec![3]).unwrap();
        assert_eq!(entities.get(2).unwrap().vehicle, None);
        assert_eq!(entities.get(3).unwrap().vehicle, Some(1));
        entities.remove(1);
        assert_eq!(entities.get(3).unwrap().vehicle, None);
    }

    #[test]
    fn external_passenger_is_retained_without_a_phantom_entity() {
        let mut entities = EntityStore::new();
        entities.spawn(spawn(1, [0.0; 3]));
        entities.spawn(spawn(2, [0.0; 3]));

        entities
            .set_passengers_with_external(1, vec![2, 99], &[99])
            .unwrap();

        assert_eq!(entities.get(1).unwrap().passengers, vec![2, 99]);
        assert!(entities.get(99).is_none());
        assert!(entities.get(2).is_some());
        assert!(entities.set_passengers(1, vec![99]).is_err());
    }

    #[test]
    fn passenger_cycle_is_rejected() {
        let mut entities = EntityStore::new();
        entities.spawn(spawn(1, [0.0; 3]));
        entities.spawn(spawn(2, [0.0; 3]));
        entities.set_passengers(1, vec![2]).unwrap();
        assert!(entities.set_passengers(2, vec![1]).is_err());
    }
}
