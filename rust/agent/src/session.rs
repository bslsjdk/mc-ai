//! Stateful tool dispatch and navigation orchestration.

use mcagent_core::{
    player::movement::MovementSample,
    runtime::{ClientPacketUpdate, ClientRuntime, ClientRuntimeError},
};
use mcagent_nav::{
    BlockTable, Physics, Pilot, PilotConfig, PilotStep, astar::Node, bridge::SourceView,
};
use mcagent_nav_client::ClientWorldSource;
use serde_json::{Value, json};
use thiserror::Error;

/// Errors at the agent/runtime boundary.
#[derive(Debug, Error)]
pub enum AgentError {
    #[error(transparent)]
    Runtime(#[from] ClientRuntimeError),
    #[error("failed to compile the embedded 1.21.1 block table: {0}")]
    BlockTable(String),
    #[error("tool argument '{0}' is missing or is not a valid integer")]
    InvalidIntegerArgument(&'static str),
    #[error("hotbar slot must be in 0..=8, got {0}")]
    InvalidHotbarSlot(i32),
    #[error("unknown agent tool: {0}")]
    UnknownTool(String),
    #[error("the local player has no initialized position sample yet")]
    PlayerPositionUnavailable,
    #[error("the client has not joined a dimension yet")]
    WorldUnavailable,
    #[error("navigation physics produced a non-finite sample")]
    InvalidPhysicsState,
    #[error("navigation is unavailable while riding an entity")]
    MountedUnsupported,
    #[error("navigation is unavailable while the player is flying")]
    FlyingUnsupported,
    #[error("navigation requires the locally controlled camera player")]
    NotCameraPlayer,
}

struct NavigationTask {
    pilot: Pilot,
    goal: Node,
}

/// One ordered client session plus its current agent navigation task.
///
/// next_update remains the only inbound reader. Tool calls never consume packets
/// behind the host's back; the host must keep forwarding updates and handling
/// vanilla control packets such as keep-alives, cookies and resource packs.
pub struct AgentSession {
    runtime: ClientRuntime,
    block_table: BlockTable,
    navigation: Option<NavigationTask>,
    navigation_ticks: u64,
}

impl AgentSession {
    pub fn new(runtime: ClientRuntime) -> Result<Self, AgentError> {
        let block_table = BlockTable::builtin().map_err(AgentError::BlockTable)?;
        Ok(Self {
            runtime,
            block_table,
            navigation: None,
            navigation_ticks: 0,
        })
    }

    #[inline]
    pub fn runtime(&self) -> &ClientRuntime {
        &self.runtime
    }

    #[inline]
    pub fn runtime_mut(&mut self) -> &mut ClientRuntime {
        &mut self.runtime
    }

    /// Receive exactly one packet. A position correction rebases the active
    /// Pilot; a dimension change cancels the route because it belongs to the
    /// previous world.
    pub async fn next_update(&mut self) -> Result<Option<ClientPacketUpdate>, AgentError> {
        let update = self.runtime.next_update().await?;
        if let Some(packet) = update.as_ref() {
            if packet.position_correction.is_some() {
                if let Some(task) = self.navigation.as_mut() {
                    task.pilot.invalidate();
                }
            }
            if matches!(packet.packet.name.as_deref(), Some("login" | "respawn")) {
                self.navigation = None;
            }
        }
        Ok(update)
    }

    /// Start a route to a feet-block coordinate. The planner reads live loaded
    /// chunks from ClientWorld and treats unknown/unloaded terrain as blocked.
    pub fn start_navigation(&mut self, goal: Node) -> Result<(), AgentError> {
        if !self.runtime.has_authoritative_position() {
            return Err(AgentError::PlayerPositionUnavailable);
        }
        if self.runtime.state().world().world().is_none() {
            return Err(AgentError::WorldUnavailable);
        }
        let movement = self.runtime.kinematics().movement;
        if !movement.is_camera {
            return Err(AgentError::NotCameraPlayer);
        }
        if movement.has_vehicle {
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            return Err(AgentError::FlyingUnsupported);
        }
        let mut pilot = Pilot::new(PilotConfig::default());
        pilot.set_goal(goal);
        self.navigation = Some(NavigationTask { pilot, goal });
        self.navigation_ticks = 0;
        Ok(())
    }

    /// Cancel the active route without sending an additional movement input.
    pub fn cancel_navigation(&mut self) -> bool {
        self.navigation.take().is_some()
    }

    /// Advance one navigation tick and send at most one vanilla movement sample.
    ///
    /// Physics is evaluated against the same live world view used by the Pilot.
    /// The sample updates ClientRuntime's local kinematics and packet tracker;
    /// later server corrections are consumed by next_update.
    pub async fn tick_navigation(&mut self) -> Result<Value, AgentError> {
        if self.navigation.is_none() {
            return Ok(json!({ "status": "idle" }));
        }
        if !self.runtime.has_authoritative_position() {
            self.navigation = None;
            return Err(AgentError::PlayerPositionUnavailable);
        }

        let kinematics = self.runtime.kinematics();
        let current = kinematics.movement;
        let position = [current.x, current.y, current.z];
        if !current.is_camera {
            self.navigation = None;
            return Err(AgentError::NotCameraPlayer);
        }
        if current.has_vehicle {
            self.navigation = None;
            return Err(AgentError::MountedUnsupported);
        }
        if self
            .runtime
            .state()
            .player()
            .abilities()
            .is_some_and(|abilities| abilities.flying)
        {
            self.navigation = None;
            return Err(AgentError::FlyingUnsupported);
        }

        let step = {
            let task = self.navigation.as_mut().expect("checked above");
            let source = ClientWorldSource::new(self.runtime.state().world());
            let view = SourceView::new(&source);
            task.pilot
                .step(&view, &self.block_table, position, current.on_ground)
        };

        match step {
            PilotStep::Move(move_tick) => {
                let velocity = [
                    current.velocity_x,
                    kinematics.velocity_y,
                    current.velocity_z,
                ];
                let simulated = {
                    let source = ClientWorldSource::new(self.runtime.state().world());
                    let view = SourceView::new(&source);
                    Physics::new(&view, &self.block_table).tick(position, velocity, move_tick.input)
                };
                if !simulated.position.iter().all(|value| value.is_finite())
                    || !simulated.velocity.iter().all(|value| value.is_finite())
                {
                    self.navigation = None;
                    return Err(AgentError::InvalidPhysicsState);
                }

                let sample = MovementSample {
                    x: simulated.position[0],
                    y: simulated.position[1],
                    z: simulated.position[2],
                    yaw: move_tick.input.yaw as f32,
                    pitch: current.pitch,
                    on_ground: simulated.on_ground,
                    velocity_x: simulated.velocity[0],
                    velocity_z: simulated.velocity[2],
                    sprinting: move_tick.input.sprint,
                    sneaking: move_tick.input.sneak,
                    is_camera: current.is_camera,
                    has_vehicle: current.has_vehicle,
                };
                self.runtime.update_movement(sample).await?;
                self.navigation_ticks = self.navigation_ticks.saturating_add(1);
                let goal = self.navigation.as_ref().map(|task| node_json(task.goal));
                Ok(json!({
                    "status": "moving",
                    "goal": goal,
                    "position": simulated.position,
                    "tick": self.navigation_ticks
                }))
            }
            PilotStep::EdgeDone => {
                let goal = self.navigation.as_ref().map(|task| node_json(task.goal));
                Ok(json!({
                    "status": "edge_done",
                    "goal": goal,
                    "tick": self.navigation_ticks
                }))
            }
            PilotStep::Arrived(at) => {
                self.navigation = None;
                Ok(json!({ "status": "arrived", "at": node_json(at) }))
            }
            PilotStep::Failed => {
                let error = self
                    .navigation
                    .as_ref()
                    .and_then(|task| task.pilot.error())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "navigation failed without a diagnostic".to_owned());
                self.navigation = None;
                Ok(json!({ "status": "failed", "error": error }))
            }
        }
    }

    /// Current player and task summary. Missing values remain JSON null rather
    /// than being presented as valid zeroes before their source has arrived.
    pub fn observe(&self) -> Value {
        let kinematics = self.runtime.kinematics();
        let movement = kinematics.movement;
        let ready = self.runtime.has_authoritative_position();
        let position = if ready {
            json!([movement.x, movement.y, movement.z])
        } else {
            Value::Null
        };
        let velocity = if ready {
            json!([
                movement.velocity_x,
                kinematics.velocity_y,
                movement.velocity_z
            ])
        } else {
            Value::Null
        };
        let player = self.runtime.state().player();
        let navigation = self
            .navigation
            .as_ref()
            .map(|task| {
                let stats = task.pilot.stats();
                json!({
                    "status": "running",
                    "goal": node_json(task.goal),
                    "plans": stats.plans,
                    "replans": stats.replans,
                    "edges": stats.edges,
                    "ticks": stats.ticks
                })
            })
            .unwrap_or_else(|| json!({ "status": "idle" }));

        json!({
            "protocol_version": self.runtime.protocol_version(),
            "position_ready": ready,
            "player": {
                "entity_id": player.entity_id(),
                "position": position,
                "velocity": velocity,
                "yaw": if ready { json!(movement.yaw) } else { Value::Null },
                "pitch": if ready { json!(movement.pitch) } else { Value::Null },
                "on_ground": if ready { json!(movement.on_ground) } else { Value::Null },
                "health": player.health(),
                "food": player.food(),
                "game_mode": player.game_mode().map(|mode| format!("{mode:?}")),
                "selected_hotbar_slot": player.selected_hotbar_slot(),
                "inventory_synced": self.runtime.state().inventory().player_inventory_synced()
            },
            "navigation": navigation
        })
    }

    /// OpenAI-style function tool descriptors for the supported actions.
    pub fn tool_definitions() -> Vec<Value> {
        tool_definitions()
    }

    /// Dispatch one semantic tool call.
    pub async fn call_tool(&mut self, name: &str, arguments: &Value) -> Result<Value, AgentError> {
        match name {
            "observe" => Ok(self.observe()),
            "navigate_to" => {
                let x = required_i32(arguments, "x")?;
                let y = required_i32(arguments, "y")?;
                let z = required_i32(arguments, "z")?;
                let goal = Node::new(x, y, z);
                self.start_navigation(goal)?;
                Ok(json!({ "status": "accepted", "goal": node_json(goal) }))
            }
            "cancel_navigation" => {
                Ok(json!({ "status": if self.cancel_navigation() { "cancelled" } else { "idle" } }))
            }
            "select_hotbar_slot" => {
                let slot = required_i32(arguments, "slot")?;
                let slot = u8::try_from(slot).map_err(|_| AgentError::InvalidHotbarSlot(slot))?;
                if slot > 8 {
                    return Err(AgentError::InvalidHotbarSlot(i32::from(slot)));
                }
                self.runtime.select_hotbar_slot(slot).await?;
                Ok(json!({ "status": "sent", "slot": slot }))
            }
            _ => Err(AgentError::UnknownTool(name.to_owned())),
        }
    }
}

fn node_json(node: Node) -> Value {
    json!({ "x": node.x, "y": node.y, "z": node.z })
}

fn required_i32(arguments: &Value, name: &'static str) -> Result<i32, AgentError> {
    arguments
        .get(name)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(AgentError::InvalidIntegerArgument(name))
}

/// Strict, closed schemas prevent misspelled fields from being silently ignored.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "observe",
                "description": "Read synchronized player status and the active navigation task.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "navigate_to",
                "description": "Navigate to a feet-block coordinate using loaded vanilla 1.21.1 world data. Unknown or unloaded terrain is not assumed to be air.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer", "description": "Destination block X coordinate." },
                        "y": { "type": "integer", "description": "Destination feet-block Y coordinate." },
                        "z": { "type": "integer", "description": "Destination block Z coordinate." }
                    },
                    "required": ["x", "y", "z"],
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "cancel_navigation",
                "description": "Cancel the current route without sending another movement input.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "select_hotbar_slot",
                "description": "Select one of the nine vanilla hotbar slots.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "slot": { "type": "integer", "minimum": 0, "maximum": 8 }
                    },
                    "required": ["slot"],
                    "additionalProperties": false
                }
            }
        }),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AgentError, required_i32, tool_definitions};

    #[test]
    fn tool_descriptors_are_unique_and_have_closed_object_schemas() {
        let definitions = tool_definitions();
        let names = definitions
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(definitions.len(), 4);
        assert_eq!(names.len(), definitions.len());
        for tool in definitions {
            assert_eq!(tool["type"], "function");
            assert_eq!(tool["function"]["parameters"]["type"], "object");
            assert_eq!(
                tool["function"]["parameters"]["additionalProperties"],
                false
            );
        }
    }

    #[test]
    fn integer_arguments_reject_fractional_and_out_of_range_values() {
        assert_eq!(required_i32(&json!({ "x": -12 }), "x").unwrap(), -12);
        assert!(matches!(
            required_i32(&json!({ "x": 1.5 }), "x"),
            Err(AgentError::InvalidIntegerArgument("x"))
        ));
        assert!(matches!(
            required_i32(&json!({ "x": 9_223_372_036_854_775_000_u64 }), "x"),
            Err(AgentError::InvalidIntegerArgument("x"))
        ));
    }
}
