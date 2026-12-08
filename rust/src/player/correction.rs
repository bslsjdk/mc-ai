//! Server-authoritative player position correction.
//!
//! Mirrors ClientPlayNetworkHandler.onPlayerPositionLook in 1.21.1:
//! relative flags add to current coordinates/angles and preserve the matching
//! velocity component; absolute fields replace state and zero that velocity.
//! The response order is Teleport Confirm followed by a full movement packet.

use super::movement::{MovementPacket, MovementSample};
use serde_json::{Value, json};

/// Relative components in PlayerPositionLookS2CPacket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelativePositionFlags {
    pub x: bool,
    pub y: bool,
    pub z: bool,
    pub yaw: bool,
    pub pitch: bool,
}

/// Server correction received from the Play listener.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionCorrection {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub teleport_id: i32,
    pub flags: RelativePositionFlags,
}

/// Local state affected by the correction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerKinematics {
    pub movement: MovementSample,
    pub velocity_y: f64,
}

impl Default for PlayerKinematics {
    fn default() -> Self {
        Self {
            movement: MovementSample::default(),
            velocity_y: 0.0,
        }
    }
}

/// Ordered client acknowledgement for a server correction.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionResponse {
    pub state: PlayerKinematics,
    pub teleport_confirm: Value,
    pub movement_ack: MovementPacket,
}

impl CorrectionResponse {
    /// Outbound packet order must be preserved by the session actor.
    pub fn ordered_payloads(&self) -> [(&'static str, Value); 2] {
        [
            ("teleport_confirm", self.teleport_confirm.clone()),
            ("position_look", self.movement_ack.payload()),
        ]
    }
}

impl PositionCorrection {
    pub fn apply(self, current: PlayerKinematics) -> CorrectionResponse {
        let flags = self.flags;
        let old = current.movement;

        let x = if flags.x { old.x + self.x } else { self.x };
        let y = if flags.y { old.y + self.y } else { self.y };
        let z = if flags.z { old.z + self.z } else { self.z };
        let yaw = if flags.yaw {
            old.yaw + self.yaw
        } else {
            self.yaw
        };
        let pitch = if flags.pitch {
            old.pitch + self.pitch
        } else {
            self.pitch
        };

        let velocity_x = if flags.x { old.velocity_x } else { 0.0 };
        let velocity_y = if flags.y {
            current.velocity_y
        } else {
            0.0
        };
        let velocity_z = if flags.z { old.velocity_z } else { 0.0 };

        let mut movement = old;
        movement.x = x;
        movement.y = y;
        movement.z = z;
        movement.yaw = yaw;
        movement.pitch = pitch;
        movement.on_ground = false;
        movement.velocity_x = velocity_x;
        movement.velocity_z = velocity_z;

        CorrectionResponse {
            state: PlayerKinematics {
                movement,
                velocity_y,
            },
            teleport_confirm: json!({ "teleportId": self.teleport_id }),
            movement_ack: MovementPacket::PositionLook {
                x,
                y,
                z,
                yaw,
                pitch,
                // Vanilla's immediate acknowledgement is sent with false.
                on_ground: false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PlayerKinematics, PositionCorrection, RelativePositionFlags};
    use crate::player::movement::{MovementPacket, MovementSample};

    fn current() -> PlayerKinematics {
        PlayerKinematics {
            movement: MovementSample {
                x: 10.0,
                y: 64.0,
                z: -5.0,
                yaw: 90.0,
                pitch: 10.0,
                on_ground: true,
                velocity_x: 0.25,
                velocity_z: -0.5,
                ..MovementSample::default()
            },
            velocity_y: 0.125,
        }
    }

    #[test]
    fn relative_axes_and_angles_are_added_and_keep_velocity() {
        let correction = PositionCorrection {
            x: 1.0,
            y: -2.0,
            z: 3.0,
            yaw: 15.0,
            pitch: -5.0,
            teleport_id: 41,
            flags: RelativePositionFlags {
                x: true,
                y: true,
                z: true,
                yaw: true,
                pitch: true,
            },
        };
        let response = correction.apply(current());
        assert_eq!(response.state.movement.x, 11.0);
        assert_eq!(response.state.movement.y, 62.0);
        assert_eq!(response.state.movement.z, -2.0);
        assert_eq!(response.state.movement.yaw, 105.0);
        assert_eq!(response.state.movement.pitch, 5.0);
        assert_eq!(response.state.movement.velocity_x, 0.25);
        assert_eq!(response.state.velocity_y, 0.125);
        assert_eq!(response.state.movement.velocity_z, -0.5);
    }

    #[test]
    fn absolute_components_replace_coordinates_and_zero_velocity() {
        let correction = PositionCorrection {
            x: 100.0,
            y: 80.0,
            z: 200.0,
            yaw: 180.0,
            pitch: 0.0,
            teleport_id: 7,
            flags: RelativePositionFlags::default(),
        };
        let response = correction.apply(current());
        assert_eq!(response.state.movement.x, 100.0);
        assert_eq!(response.state.movement.y, 80.0);
        assert_eq!(response.state.movement.z, 200.0);
        assert_eq!(response.state.movement.yaw, 180.0);
        assert_eq!(response.state.movement.pitch, 0.0);
        assert_eq!(response.state.movement.velocity_x, 0.0);
        assert_eq!(response.state.velocity_y, 0.0);
        assert_eq!(response.state.movement.velocity_z, 0.0);
    }

    #[test]
    fn correction_acknowledges_teleport_before_full_movement() {
        let response = PositionCorrection {
            x: 1.0,
            y: 2.0,
            z: 3.0,
            yaw: 4.0,
            pitch: 5.0,
            teleport_id: 99,
            flags: RelativePositionFlags::default(),
        }
        .apply(current());

        let packets = response.ordered_payloads();
        assert_eq!(packets[0].0, "teleport_confirm");
        assert_eq!(packets[0].1["teleportId"], 99);
        assert_eq!(packets[1].0, "position_look");
        assert_eq!(packets[1].1["onGround"], false);
        assert!(matches!(
            response.movement_ack,
            MovementPacket::PositionLook { .. }
        ));
    }
}
