//! Vanilla-style player movement packet selection.
//!
//! This module only decides which movement packets must be sent. Physics and
//! input integration live above it; the session actor serializes the returned
//! actions onto the connection.

use serde_json::{Value, json};

/// Position/rotation state sampled after a local player tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementSample {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub velocity_x: f64,
    pub velocity_z: f64,
    pub sprinting: bool,
    pub sneaking: bool,
    /// True only when this player is the locally controlled camera/player.
    pub is_camera: bool,
    /// True when the player is riding an entity.
    pub has_vehicle: bool,
}

impl Default for MovementSample {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
            velocity_x: 0.0,
            velocity_z: 0.0,
            sprinting: false,
            sneaking: false,
            is_camera: true,
            has_vehicle: false,
        }
    }
}

/// ClientCommand packet actions emitted only when sprint/sneak state changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerCommand {
    StartSprinting,
    StopSprinting,
    StartSneaking,
    StopSneaking,
}

impl PlayerCommand {
    /// Value expected by minecraft-data's 1.21.1 entity_action mapper.
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::StartSneaking => "start_sneaking",
            Self::StopSneaking => "stop_sneaking",
            Self::StartSprinting => "start_sprinting",
            Self::StopSprinting => "stop_sprinting",
        }
    }

    pub fn packet_payload(self, entity_id: i32) -> Value {
        json!({
            "entityId": entity_id,
            "actionId": self.wire_name(),
            "jumpBoost": 0
        })
    }
}

/// Selected movement packet, matching the four variants in vanilla 1.21.1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MovementPacket {
    Position {
        x: f64,
        y: f64,
        z: f64,
        on_ground: bool,
    },
    Look {
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
    PositionLook {
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    },
    Ground {
        on_ground: bool,
    },
}

impl MovementPacket {
    /// Packet name from the pinned 1.21.1 minecraft-data schema.
    pub const fn packet_name(self) -> &'static str {
        match self {
            Self::Position { .. } => "position",
            Self::Look { .. } => "look",
            Self::PositionLook { .. } => "position_look",
            Self::Ground { .. } => "flying",
        }
    }

    pub fn payload(self) -> Value {
        match self {
            Self::Position { x, y, z, on_ground } => {
                json!({ "x": x, "y": y, "z": z, "onGround": on_ground })
            }
            Self::Look {
                yaw,
                pitch,
                on_ground,
            } => json!({ "yaw": yaw, "pitch": pitch, "onGround": on_ground }),
            Self::PositionLook {
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            } => json!({
                "x": x,
                "y": y,
                "z": z,
                "yaw": yaw,
                "pitch": pitch,
                "onGround": on_ground
            }),
            Self::Ground { on_ground } => json!({ "onGround": on_ground }),
        }
    }
}

/// Ordered output for one player tick.
#[derive(Debug, Clone, PartialEq)]
pub struct MovementUpdate {
    /// Commands are ordered before movement, matching vanilla send order.
    pub commands: Vec<PlayerCommand>,
    pub movement: Option<MovementPacket>,
}

impl MovementUpdate {
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.movement.is_none()
    }
}

/// State required to select the minimal movement packet.
#[derive(Debug, Clone)]
pub struct MovementTracker {
    last_x: f64,
    last_y: f64,
    last_z: f64,
    last_yaw: f32,
    last_pitch: f32,
    last_on_ground: bool,
    last_sprinting: bool,
    last_sneaking: bool,
    ticks_since_position_packet: u32,
}

impl Default for MovementTracker {
    fn default() -> Self {
        Self::new(MovementSample::default())
    }
}

impl MovementTracker {
    pub const POSITION_EPSILON_SQUARED: f64 = 2.0e-4_f64 * 2.0e-4_f64;
    pub const POSITION_REMINDER_TICKS: u32 = 20;

    pub const fn new(initial: MovementSample) -> Self {
        Self {
            last_x: initial.x,
            last_y: initial.y,
            last_z: initial.z,
            last_yaw: initial.yaw,
            last_pitch: initial.pitch,
            last_on_ground: initial.on_ground,
            last_sprinting: initial.sprinting,
            last_sneaking: initial.sneaking,
            ticks_since_position_packet: 0,
        }
    }

    pub const fn ticks_since_position_packet(&self) -> u32 {
        self.ticks_since_position_packet
    }

    /// Rebase movement comparisons after a server correction or respawn.
    ///
    /// The next local sample must be compared with the corrected position and
    /// action flags, not with coordinates that the server has already rejected.
    pub fn reset(&mut self, sample: MovementSample) {
        *self = Self::new(sample);
    }

    /// Choose only the packets vanilla would emit for this tick.
    ///
    /// Sprint transitions are checked before the camera guard. Sneak and
    /// movement updates are emitted only for the local camera/player.
    pub fn update(&mut self, sample: MovementSample) -> MovementUpdate {
        let mut commands = Vec::with_capacity(2);

        if sample.sprinting != self.last_sprinting {
            commands.push(if sample.sprinting {
                PlayerCommand::StartSprinting
            } else {
                PlayerCommand::StopSprinting
            });
            self.last_sprinting = sample.sprinting;
        }

        if !sample.is_camera {
            return MovementUpdate {
                commands,
                movement: None,
            };
        }

        if sample.sneaking != self.last_sneaking {
            commands.push(if sample.sneaking {
                PlayerCommand::StartSneaking
            } else {
                PlayerCommand::StopSneaking
            });
            self.last_sneaking = sample.sneaking;
        }

        let dx = sample.x - self.last_x;
        let dy = sample.y - self.last_y;
        let dz = sample.z - self.last_z;
        let squared_distance = dx * dx + dy * dy + dz * dz;

        self.ticks_since_position_packet = self.ticks_since_position_packet.saturating_add(1);
        let position_changed = squared_distance > Self::POSITION_EPSILON_SQUARED
            || self.ticks_since_position_packet >= Self::POSITION_REMINDER_TICKS;
        let rotation_changed = sample.yaw != self.last_yaw || sample.pitch != self.last_pitch;

        let movement = if sample.has_vehicle {
            Some(MovementPacket::PositionLook {
                // Vanilla uses this packet variant with the vehicle velocity
                // in X/Z and the -999 sentinel in Y while mounted.
                x: sample.velocity_x,
                y: -999.0,
                z: sample.velocity_z,
                yaw: sample.yaw,
                pitch: sample.pitch,
                on_ground: sample.on_ground,
            })
        } else if position_changed && rotation_changed {
            Some(MovementPacket::PositionLook {
                x: sample.x,
                y: sample.y,
                z: sample.z,
                yaw: sample.yaw,
                pitch: sample.pitch,
                on_ground: sample.on_ground,
            })
        } else if position_changed {
            Some(MovementPacket::Position {
                x: sample.x,
                y: sample.y,
                z: sample.z,
                on_ground: sample.on_ground,
            })
        } else if rotation_changed {
            Some(MovementPacket::Look {
                yaw: sample.yaw,
                pitch: sample.pitch,
                on_ground: sample.on_ground,
            })
        } else if self.last_on_ground != sample.on_ground {
            Some(MovementPacket::Ground {
                on_ground: sample.on_ground,
            })
        } else {
            None
        };

        if position_changed {
            self.last_x = sample.x;
            self.last_y = sample.y;
            self.last_z = sample.z;
            self.ticks_since_position_packet = 0;
        }
        if rotation_changed {
            self.last_yaw = sample.yaw;
            self.last_pitch = sample.pitch;
        }
        self.last_on_ground = sample.on_ground;

        MovementUpdate { commands, movement }
    }
}

#[cfg(test)]
mod tests {
    use super::{MovementPacket, MovementSample, MovementTracker, PlayerCommand};

    fn sample() -> MovementSample {
        MovementSample {
            x: 1.0,
            y: 64.0,
            z: 1.0,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            ..MovementSample::default()
        }
    }

    #[test]
    fn stationary_player_sends_only_ground_change_and_20_tick_reminder() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);

        for _ in 0..19 {
            assert!(tracker.update(initial).movement.is_none());
        }
        let reminder = tracker.update(initial);
        assert_eq!(
            reminder.movement,
            Some(MovementPacket::Position {
                x: initial.x,
                y: initial.y,
                z: initial.z,
                on_ground: true
            })
        );
        assert_eq!(tracker.ticks_since_position_packet(), 0);
    }

    #[test]
    fn position_rotation_and_ground_choose_minimal_variant() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);

        let mut moved = initial;
        moved.x += 0.01;
        assert!(matches!(
            tracker.update(moved).movement,
            Some(MovementPacket::Position { .. })
        ));

        moved.yaw = 90.0;
        assert!(matches!(
            tracker.update(moved).movement,
            Some(MovementPacket::Look { .. })
        ));

        moved.y += 0.01;
        moved.pitch = 10.0;
        assert!(matches!(
            tracker.update(moved).movement,
            Some(MovementPacket::PositionLook { .. })
        ));

        moved.on_ground = false;
        let ground_only = tracker.update(moved);
        assert_eq!(
            ground_only.movement,
            Some(MovementPacket::Ground { on_ground: false })
        );
    }

    #[test]
    fn reset_rebases_all_reported_state_after_server_correction() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);
        let mut corrected = initial;
        corrected.x = 128.5;
        corrected.y = 72.0;
        corrected.z = -44.25;
        corrected.yaw = 135.0;
        corrected.pitch = -12.0;
        corrected.sprinting = true;
        corrected.sneaking = true;
        corrected.on_ground = false;

        tracker.reset(corrected);
        assert_eq!(tracker.ticks_since_position_packet(), 0);
        assert!(tracker.update(corrected).is_empty());

        let mut next = corrected;
        next.x += 0.01;
        let update = tracker.update(next);
        assert!(matches!(
            update.movement,
            Some(MovementPacket::Position { x, .. }) if x == next.x
        ));
        assert!(update.commands.is_empty());
    }

    #[test]
    fn sprint_and_sneak_are_edge_triggered() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);
        let mut next = initial;
        next.sprinting = true;
        next.sneaking = true;
        assert_eq!(
            tracker.update(next).commands,
            vec![PlayerCommand::StartSprinting, PlayerCommand::StartSneaking]
        );
        assert!(tracker.update(next).commands.is_empty());

        next.sprinting = false;
        next.sneaking = false;
        assert_eq!(
            tracker.update(next).commands,
            vec![PlayerCommand::StopSprinting, PlayerCommand::StopSneaking]
        );
    }

    #[test]
    fn vehicle_uses_vanilla_velocity_sentinel_form() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);
        let mut mounted = initial;
        mounted.has_vehicle = true;
        mounted.velocity_x = 0.4;
        mounted.velocity_z = -0.2;
        assert_eq!(
            tracker.update(mounted).movement,
            Some(MovementPacket::PositionLook {
                x: 0.4,
                y: -999.0,
                z: -0.2,
                yaw: mounted.yaw,
                pitch: mounted.pitch,
                on_ground: mounted.on_ground,
            })
        );
    }

    #[test]
    fn non_camera_player_does_not_emit_sneak_or_movement() {
        let initial = sample();
        let mut tracker = MovementTracker::new(initial);
        let mut remote = initial;
        remote.is_camera = false;
        remote.sprinting = true;
        remote.sneaking = true;
        let update = tracker.update(remote);
        assert_eq!(update.commands, vec![PlayerCommand::StartSprinting]);
        assert!(update.movement.is_none());
    }
}
