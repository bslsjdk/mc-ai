//! Authoritative state for the locally controlled player.
//!
//! This module only consumes values decoded from vanilla 1.21.1 packets. It
//! does not predict physics or send actions; those responsibilities stay in
//! the controller/runtime layer.

use std::collections::BTreeMap;

use crate::entity::{AttributeState, AttributeUpdate, EntityEffect};
use serde_json::Value;
use thiserror::Error;

/// Vanilla game-mode IDs used by Join Game and Change Game State.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
    Unknown,
}

impl GameMode {
    pub const fn from_id(id: i32) -> Self {
        match id {
            0 => Self::Survival,
            1 => Self::Creative,
            2 => Self::Adventure,
            3 => Self::Spectator,
            _ => Self::Unknown,
        }
    }

    pub fn from_spawn_name(name: &str) -> Self {
        match name {
            "survival" => Self::Survival,
            "creative" => Self::Creative,
            "adventure" => Self::Adventure,
            "spectator" => Self::Spectator,
            _ => Self::Unknown,
        }
    }

    pub const fn id(self) -> Option<i32> {
        match self {
            Self::Survival => Some(0),
            Self::Creative => Some(1),
            Self::Adventure => Some(2),
            Self::Spectator => Some(3),
            Self::Unknown => None,
        }
    }
}

/// The decoded Player Abilities bit flags and movement speeds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerAbilities {
    pub invulnerable: bool,
    pub flying: bool,
    pub allow_flying: bool,
    pub creative: bool,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl PlayerAbilities {
    fn from_packet(data: &Value) -> Result<Self, PlayerStateError> {
        let flags = field_i8(data, "flags")? as u8;
        Ok(Self {
            invulnerable: flags & 0x01 != 0,
            flying: flags & 0x02 != 0,
            allow_flying: flags & 0x04 != 0,
            creative: flags & 0x08 != 0,
            flying_speed: field_f32(data, "flyingSpeed")?,
            walking_speed: field_f32(data, "walkingSpeed")?,
        })
    }
}

/// Changed player-owned state after applying one decoded packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerUpdate {
    Ignored,
    VitalsChanged,
    ExperienceChanged,
    AbilitiesChanged,
    VelocityChanged,
    GameModeChanged(GameMode),
    HotbarSlotChanged(u8),
    MetadataChanged { entries: usize },
    AttributesChanged { attributes: usize },
    EffectChanged { effect_id: i32 },
    EffectRemoved { effect_id: i32, existed: bool },
}

#[derive(Debug, Error)]
pub enum PlayerStateError {
    #[error("player packet is missing or has invalid field {0}")]
    InvalidField(&'static str),
    #[error("player packet field {field} has invalid value {value}")]
    InvalidValue { field: &'static str, value: String },
}

/// Snapshot of the player controlled by this client.
///
/// Fields remain optional until the server has sent their authoritative value;
/// this avoids presenting default zeroes as real health, XP or ability state.
#[derive(Debug, Default)]
pub struct PlayerState {
    entity_id: Option<i32>,
    vehicle_id: Option<i32>,
    game_mode: Option<GameMode>,
    health: Option<f32>,
    food: Option<i32>,
    food_saturation: Option<f32>,
    experience_bar: Option<f32>,
    experience_level: Option<i32>,
    total_experience: Option<i32>,
    abilities: Option<PlayerAbilities>,
    velocity: Option<[f64; 3]>,
    selected_hotbar_slot: Option<u8>,
    entity_metadata: BTreeMap<u8, Value>,
    attributes: BTreeMap<i32, AttributeState>,
    effects: BTreeMap<i32, EntityEffect>,
}

impl PlayerState {
    /// Apply Join Game identity and initial SpawnInfo values.
    pub fn apply_join(&mut self, entity_id: i32, spawn_info: &Value) {
        self.entity_id = Some(entity_id);
        self.vehicle_id = None;
        self.velocity = None;
        self.entity_metadata.clear();
        self.attributes.clear();
        self.effects.clear();
        self.apply_spawn_info(spawn_info);
    }

    /// Reset values invalidated by a respawn while retaining persistent player
    /// identity and XP until the server sends their next authoritative updates.
    pub fn apply_respawn(&mut self, spawn_info: &Value) {
        self.health = None;
        self.vehicle_id = None;
        self.food = None;
        self.food_saturation = None;
        self.velocity = None;
        self.entity_metadata.clear();
        self.attributes.clear();
        self.effects.clear();
        self.apply_spawn_info(spawn_info);
    }

    fn apply_spawn_info(&mut self, spawn_info: &Value) {
        if let Some(name) = spawn_info.get("gamemode").and_then(Value::as_str) {
            self.game_mode = Some(GameMode::from_spawn_name(name));
        }
    }

    /// Apply metadata attached to the local player entity.
    ///
    /// Join Game creates the local player directly rather than through a
    /// Spawn Entity packet, so this metadata must not be inserted into the
    /// remote-entity store with fabricated spawn data.
    pub fn apply_entity_metadata(
        &mut self,
        data: &Value,
    ) -> Result<PlayerUpdate, PlayerStateError> {
        let entries = data
            .get("metadata")
            .and_then(Value::as_array)
            .ok_or(PlayerStateError::InvalidField("metadata"))?;
        let updates = entries
            .iter()
            .map(|entry| {
                let key = entry
                    .get("key")
                    .and_then(Value::as_u64)
                    .and_then(|value| u8::try_from(value).ok())
                    .ok_or(PlayerStateError::InvalidField("metadata[].key"))?;
                let value = entry
                    .get("value")
                    .cloned()
                    .ok_or(PlayerStateError::InvalidField("metadata[].value"))?;
                Ok((key, value))
            })
            .collect::<Result<Vec<_>, PlayerStateError>>()?;

        let count = updates.len();
        for (key, value) in updates {
            self.entity_metadata.insert(key, value);
        }
        Ok(PlayerUpdate::MetadataChanged { entries: count })
    }

    /// Apply an Entity Effect packet targeting the locally controlled player.
    pub fn apply_entity_effect(&mut self, data: &Value) -> Result<PlayerUpdate, PlayerStateError> {
        let entity_id = field_i32(data, "entityId")?;
        if self.entity_id != Some(entity_id) {
            return Err(PlayerStateError::InvalidValue {
                field: "entityId",
                value: entity_id.to_string(),
            });
        }
        let flags = field_u8(data, "flags")?;
        let effect = EntityEffect {
            effect_id: field_i32(data, "effectId")?,
            amplifier: field_i32(data, "amplifier")?,
            duration_ticks: field_i32(data, "duration")?,
            ambient: flags & 0x01 != 0,
            show_particles: flags & 0x02 != 0,
            show_icon: flags & 0x04 != 0,
        };
        let effect_id = effect.effect_id;
        self.effects.insert(effect_id, effect);
        Ok(PlayerUpdate::EffectChanged { effect_id })
    }

    /// Apply a Remove Entity Effect packet targeting the locally controlled player.
    pub fn remove_entity_effect(&mut self, data: &Value) -> Result<PlayerUpdate, PlayerStateError> {
        let entity_id = field_i32(data, "entityId")?;
        if self.entity_id != Some(entity_id) {
            return Err(PlayerStateError::InvalidValue {
                field: "entityId",
                value: entity_id.to_string(),
            });
        }
        let effect_id = field_i32(data, "effectId")?;
        let existed = self.effects.remove(&effect_id).is_some();
        Ok(PlayerUpdate::EffectRemoved { effect_id, existed })
    }

    /// Apply an Entity Velocity packet targeting the locally controlled player.
    ///
    /// Protocol 767 encodes each velocity component as a signed short in units
    /// of 1/8000 block per tick, matching EntityStore's remote-entity handling.
    pub fn apply_entity_velocity(
        &mut self,
        data: &Value,
    ) -> Result<PlayerUpdate, PlayerStateError> {
        let entity_id = field_i32(data, "entityId")?;
        if self.entity_id != Some(entity_id) {
            return Err(PlayerStateError::InvalidValue {
                field: "entityId",
                value: entity_id.to_string(),
            });
        }
        let velocity = data
            .get("velocity")
            .filter(|value| value.is_object())
            .ok_or(PlayerStateError::InvalidField("velocity"))?;
        let scale = 1.0 / 8000.0;
        self.velocity = Some([
            f64::from(field_i16(velocity, "x")?) * scale,
            f64::from(field_i16(velocity, "y")?) * scale,
            f64::from(field_i16(velocity, "z")?) * scale,
        ]);
        Ok(PlayerUpdate::VelocityChanged)
    }

    /// Apply decoded entity attribute entries belonging to the local player.
    pub fn apply_attribute_updates(&mut self, updates: Vec<AttributeUpdate>) -> PlayerUpdate {
        let count = updates.len();
        for update in updates {
            self.attributes.insert(update.attribute_id, update.state);
        }
        PlayerUpdate::AttributesChanged { attributes: count }
    }

    /// Apply player-owned Play packets. Unknown packet names are ignored.
    pub fn apply_packet(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<PlayerUpdate, PlayerStateError> {
        match name {
            "update_health" => {
                self.health = Some(field_f32(data, "health")?);
                self.food = Some(field_i32(data, "food")?);
                self.food_saturation = Some(field_f32(data, "foodSaturation")?);
                Ok(PlayerUpdate::VitalsChanged)
            }
            "experience" => {
                self.experience_bar = Some(field_f32(data, "experienceBar")?);
                self.experience_level = Some(field_i32(data, "level")?);
                self.total_experience = Some(field_i32(data, "totalExperience")?);
                Ok(PlayerUpdate::ExperienceChanged)
            }
            "abilities" => {
                self.abilities = Some(PlayerAbilities::from_packet(data)?);
                Ok(PlayerUpdate::AbilitiesChanged)
            }
            "held_item_slot" => {
                let raw = field_i8(data, "slot")?;
                let slot = u8::try_from(raw).map_err(|_| PlayerStateError::InvalidValue {
                    field: "slot",
                    value: raw.to_string(),
                })?;
                if slot > 8 {
                    return Err(PlayerStateError::InvalidValue {
                        field: "slot",
                        value: slot.to_string(),
                    });
                }
                self.selected_hotbar_slot = Some(slot);
                Ok(PlayerUpdate::HotbarSlotChanged(slot))
            }
            "game_state_change"
                if data.get("reason").and_then(Value::as_str) == Some("change_game_mode") =>
            {
                let raw = field_f32(data, "gameMode")?;
                if !raw.is_finite() || raw.fract() != 0.0 {
                    return Err(PlayerStateError::InvalidValue {
                        field: "gameMode",
                        value: raw.to_string(),
                    });
                }
                let mode = GameMode::from_id(raw as i32);
                self.game_mode = Some(mode);
                Ok(PlayerUpdate::GameModeChanged(mode))
            }
            _ => Ok(PlayerUpdate::Ignored),
        }
    }

    #[inline]
    pub fn entity_metadata(&self) -> &BTreeMap<u8, Value> {
        &self.entity_metadata
    }

    #[inline]
    pub fn attributes(&self) -> &BTreeMap<i32, AttributeState> {
        &self.attributes
    }

    #[inline]
    pub fn effects(&self) -> &BTreeMap<i32, EntityEffect> {
        &self.effects
    }

    #[inline]
    pub const fn entity_id(&self) -> Option<i32> {
        self.entity_id
    }

    /// Apply the authoritative passenger list for one vehicle.
    /// Returns true only when the local player's vehicle relationship changed.
    pub fn apply_vehicle_passenger_list(&mut self, vehicle_id: i32, passenger_ids: &[i32]) -> bool {
        let Some(player_id) = self.entity_id else {
            return false;
        };
        if passenger_ids.contains(&player_id) {
            let changed = self.vehicle_id != Some(vehicle_id);
            self.vehicle_id = Some(vehicle_id);
            changed
        } else if self.vehicle_id == Some(vehicle_id) {
            self.vehicle_id = None;
            true
        } else {
            false
        }
    }

    /// Clear a mount relationship when its vehicle is destroyed.
    pub fn clear_vehicle_if(&mut self, vehicle_id: i32) -> bool {
        if self.vehicle_id == Some(vehicle_id) {
            self.vehicle_id = None;
            true
        } else {
            false
        }
    }

    #[inline]
    pub const fn vehicle_id(&self) -> Option<i32> {
        self.vehicle_id
    }

    #[inline]
    pub const fn game_mode(&self) -> Option<GameMode> {
        self.game_mode
    }

    #[inline]
    pub const fn health(&self) -> Option<f32> {
        self.health
    }

    #[inline]
    pub const fn food(&self) -> Option<i32> {
        self.food
    }

    #[inline]
    pub const fn food_saturation(&self) -> Option<f32> {
        self.food_saturation
    }

    #[inline]
    pub const fn experience_bar(&self) -> Option<f32> {
        self.experience_bar
    }

    #[inline]
    pub const fn experience_level(&self) -> Option<i32> {
        self.experience_level
    }

    #[inline]
    pub const fn total_experience(&self) -> Option<i32> {
        self.total_experience
    }

    #[inline]
    pub const fn abilities(&self) -> Option<PlayerAbilities> {
        self.abilities
    }

    #[inline]
    pub const fn selected_hotbar_slot(&self) -> Option<u8> {
        self.selected_hotbar_slot
    }

    #[inline]
    pub const fn velocity(&self) -> Option<[f64; 3]> {
        self.velocity
    }

    /// Record a locally initiated held-item selection after its packet is sent.
    pub(crate) fn set_selected_hotbar_slot(&mut self, slot: u8) {
        debug_assert!(slot <= 8);
        self.selected_hotbar_slot = Some(slot);
    }
}

fn field_i8(data: &Value, field: &'static str) -> Result<i8, PlayerStateError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| i8::try_from(value).ok())
        .ok_or(PlayerStateError::InvalidField(field))
}

fn field_u8(data: &Value, field: &'static str) -> Result<u8, PlayerStateError> {
    data.get(field)
        .and_then(Value::as_u64)
        .and_then(|value| u8::try_from(value).ok())
        .ok_or(PlayerStateError::InvalidField(field))
}

fn field_i16(data: &Value, field: &'static str) -> Result<i16, PlayerStateError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| i16::try_from(value).ok())
        .ok_or(PlayerStateError::InvalidField(field))
}

fn field_i32(data: &Value, field: &'static str) -> Result<i32, PlayerStateError> {
    data.get(field)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(PlayerStateError::InvalidField(field))
}

fn field_f32(data: &Value, field: &'static str) -> Result<f32, PlayerStateError> {
    data.get(field)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or(PlayerStateError::InvalidField(field))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{EntityEffect, GameMode, PlayerAbilities, PlayerState, PlayerUpdate};

    #[test]
    fn join_and_vitals_packets_build_authoritative_player_snapshot() {
        let mut player = PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));
        assert_eq!(player.entity_id(), Some(42));
        assert_eq!(player.game_mode(), Some(GameMode::Survival));

        assert_eq!(
            player
                .apply_packet(
                    "update_health",
                    &json!({
                        "health": 16.5,
                        "food": 13,
                        "foodSaturation": 4.0
                    }),
                )
                .unwrap(),
            PlayerUpdate::VitalsChanged
        );
        assert_eq!(player.health(), Some(16.5));
        assert_eq!(player.food(), Some(13));
        assert_eq!(player.food_saturation(), Some(4.0));
    }

    #[test]
    fn local_player_velocity_uses_protocol_767_fixed_point_scale_and_resets_on_respawn() {
        let mut player = PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));

        assert_eq!(
            player
                .apply_entity_velocity(&json!({
                    "entityId": 42,
                    "velocity": { "x": 8000, "y": -4000, "z": 2000 }
                }))
                .unwrap(),
            PlayerUpdate::VelocityChanged
        );
        assert_eq!(player.velocity(), Some([1.0, -0.5, 0.25]));

        player.apply_respawn(&json!({ "gamemode": "adventure" }));
        assert_eq!(player.velocity(), None);
    }

    #[test]
    fn local_vehicle_state_tracks_authoritative_passenger_lists() {
        let mut player = PlayerState::default();
        player.apply_join(7, &json!({ "gamemode": "survival" }));

        assert!(player.apply_vehicle_passenger_list(99, &[7, 42]));
        assert_eq!(player.vehicle_id(), Some(99));
        // A list containing the local player on another vehicle means a mount
        // switch. A later stale list from the old vehicle must not undo it.
        assert!(player.apply_vehicle_passenger_list(100, &[7]));
        assert_eq!(player.vehicle_id(), Some(100));
        assert!(!player.apply_vehicle_passenger_list(99, &[42]));
        assert_eq!(player.vehicle_id(), Some(100));
        assert!(player.apply_vehicle_passenger_list(100, &[42]));
        assert_eq!(player.vehicle_id(), None);

        assert!(player.apply_vehicle_passenger_list(99, &[7]));
        assert!(!player.clear_vehicle_if(100));
        assert!(player.clear_vehicle_if(99));
        assert_eq!(player.vehicle_id(), None);

        player.apply_vehicle_passenger_list(99, &[7]);
        player.apply_respawn(&json!({ "gamemode": "adventure" }));
        assert_eq!(player.vehicle_id(), None);
    }

    #[test]
    fn abilities_experience_hotbar_and_game_mode_are_decoded() {
        let mut player = PlayerState::default();
        assert_eq!(
            player
                .apply_packet(
                    "abilities",
                    &json!({
                        "flags": 7,
                        "flyingSpeed": 0.05,
                        "walkingSpeed": 0.1
                    }),
                )
                .unwrap(),
            PlayerUpdate::AbilitiesChanged
        );
        assert_eq!(
            player.abilities(),
            Some(PlayerAbilities {
                invulnerable: true,
                flying: true,
                allow_flying: true,
                creative: false,
                flying_speed: 0.05,
                walking_speed: 0.1,
            })
        );

        assert_eq!(
            player
                .apply_packet(
                    "experience",
                    &json!({
                        "experienceBar": 0.75,
                        "level": 19,
                        "totalExperience": 430
                    }),
                )
                .unwrap(),
            PlayerUpdate::ExperienceChanged
        );
        assert_eq!(player.experience_bar(), Some(0.75));
        assert_eq!(player.experience_level(), Some(19));
        assert_eq!(player.total_experience(), Some(430));

        assert_eq!(
            player
                .apply_packet("held_item_slot", &json!({ "slot": 8 }))
                .unwrap(),
            PlayerUpdate::HotbarSlotChanged(8)
        );
        assert_eq!(player.selected_hotbar_slot(), Some(8));

        assert_eq!(
            player
                .apply_packet(
                    "game_state_change",
                    &json!({ "reason": "change_game_mode", "gameMode": 1.0 }),
                )
                .unwrap(),
            PlayerUpdate::GameModeChanged(GameMode::Creative)
        );
        assert_eq!(player.game_mode(), Some(GameMode::Creative));
    }

    #[test]
    fn local_player_entity_effects_are_authoritative_and_reset_on_respawn() {
        let mut player = PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));

        assert_eq!(
            player
                .apply_entity_effect(&json!({
                    "entityId": 42,
                    "effectId": 1,
                    "amplifier": 2,
                    "duration": 600,
                    "flags": 7
                }))
                .unwrap(),
            PlayerUpdate::EffectChanged { effect_id: 1 }
        );
        assert_eq!(
            player.effects().get(&1),
            Some(&EntityEffect {
                effect_id: 1,
                amplifier: 2,
                duration_ticks: 600,
                ambient: true,
                show_particles: true,
                show_icon: true
            })
        );

        assert_eq!(
            player
                .remove_entity_effect(&json!({ "entityId": 42, "effectId": 1 }))
                .unwrap(),
            PlayerUpdate::EffectRemoved {
                effect_id: 1,
                existed: true
            }
        );
        assert!(player.effects().is_empty());

        player
            .apply_entity_effect(&json!({
                "entityId": 42,
                "effectId": 1,
                "amplifier": 0,
                "duration": 120,
                "flags": 0
            }))
            .unwrap();
        player.apply_respawn(&json!({ "gamemode": "adventure" }));
        assert!(player.effects().is_empty());
    }

    #[test]
    fn respawn_invalidates_vitals_but_keeps_identity_and_experience() {
        let mut player = PlayerState::default();
        player.apply_join(42, &json!({ "gamemode": "survival" }));
        player
            .apply_packet(
                "update_health",
                &json!({ "health": 0.0, "food": 0, "foodSaturation": 0.0 }),
            )
            .unwrap();
        player
            .apply_packet(
                "experience",
                &json!({ "experienceBar": 0.25, "level": 5, "totalExperience": 50 }),
            )
            .unwrap();

        player.apply_respawn(&json!({ "gamemode": "adventure" }));
        assert_eq!(player.entity_id(), Some(42));
        assert_eq!(player.game_mode(), Some(GameMode::Adventure));
        assert_eq!(player.health(), None);
        assert_eq!(player.food(), None);
        assert_eq!(player.food_saturation(), None);
        assert_eq!(player.experience_level(), Some(5));
        assert_eq!(player.total_experience(), Some(50));
    }
}
