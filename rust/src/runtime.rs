//! High-level vanilla client facade joining protocol, world and entity state.
//!
//! A single mutable owner drives inbound reads so packet order, decoded state
//! application and protocol-transition acknowledgements cannot race each other.
//! Outbound writes use the connection's bounded queue and are issued between
//! receive polls; a dedicated command-channel actor can be layered above this API.

use std::time::Instant;

use serde_json::Value;
use thiserror::Error;

use crate::{
    client::{ClientState, ClientStateError, ClientUpdate},
    entity_runtime::EntityUpdate,
    net::{ConnectionError, InboundPacket, MinecraftConnection},
    player::{
        correction::{
            CorrectionResponse, PlayerKinematics, PositionCorrection, RelativePositionFlags,
        },
        interaction::{
            BlockPos, BlockUse, DigPacket, EntityInteraction, Face, ItemUse, MiningMode,
            MiningTracker, MiningUpdate, PendingUpdateSequence, PlayerAction, SelectedSlotTracker,
        },
        inventory::{ClickPacket, SlotClickAction},
        inventory_runtime::{
            CraftingPredictionContext, InventoryActionEvent, InventoryRuntime,
            InventoryRuntimeError, PredictedDropEvent,
        },
        mining::{
            MiningAdapterError, MiningBreakContext, MiningBreakError,
            build_vanilla_mining_break_context, vanilla_block_is_air,
        },
        movement::{MovementSample, MovementTracker, MovementUpdate},
    },
    protocol::schema::ProtocolState,
    session::SessionAction,
    world::{runtime::ClientWorldError, state::BlockPosition},
};

/// Mirror the authoritative mount relation into the movement state.
///
/// Vehicle velocity is taken from the tracked vehicle entity, never from the
/// local player's last walking velocity. When the vehicle is outside the local
/// tracking set, use a zero velocity rather than emitting stale player motion.
fn sync_vehicle_kinematics(
    state: &ClientState,
    kinematics: &mut PlayerKinematics,
    previous_vehicle_id: Option<i32>,
    packet_name: Option<&str>,
    packet_data: Option<&Value>,
) {
    let vehicle_id = state.player().vehicle_id();
    kinematics.movement.has_vehicle = vehicle_id.is_some();

    let vehicle_velocity_changed = vehicle_id.is_some_and(|id| {
        packet_name == Some("entity_velocity")
            && packet_data
                .and_then(|data| data.get("entityId"))
                .and_then(Value::as_i64)
                .and_then(|value| i32::try_from(value).ok())
                == Some(id)
    });
    if previous_vehicle_id == vehicle_id && !vehicle_velocity_changed {
        return;
    }

    let velocity = if let Some(vehicle_id) = vehicle_id {
        state
            .entities()
            .store()
            .get(vehicle_id)
            .map(|entity| entity.transform.velocity)
            .unwrap_or([0.0; 3])
    } else {
        state.player().velocity().unwrap_or([0.0; 3])
    };

    kinematics.movement.velocity_x = velocity[0];
    kinematics.velocity_y = velocity[1];
    kinematics.movement.velocity_z = velocity[2];
}

/// Make the wire-facing movement sample agree with the authoritative mount
/// relation and its tracked vehicle velocity.
fn sync_movement_sample(sample: &mut MovementSample, kinematics: &PlayerKinematics, mounted: bool) {
    sample.has_vehicle = mounted;
    if mounted {
        sample.velocity_x = kinematics.movement.velocity_x;
        sample.velocity_z = kinematics.movement.velocity_z;
    }
}

/// Result of receiving one packet and applying it to the unified client state.
#[derive(Debug)]
pub struct ClientPacketUpdate {
    /// Original decoded packet (or raw packet when its ID is unknown).
    pub packet: InboundPacket,
    /// State change produced by the world/entity dispatcher.
    pub update: ClientUpdate,
    /// Protocol transition automatically acknowledged after state application.
    pub acknowledged_transition: Option<SessionAction>,
    /// Server position correction applied and acknowledged in vanilla packet order.
    pub position_correction: Option<CorrectionResponse>,
}

/// One of the primary and secondary effects available from a Vanilla Beacon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeaconEffect {
    Speed,
    Haste,
    Resistance,
    JumpBoost,
    Strength,
    Regeneration,
}

impl BeaconEffect {
    /// Namespaced ID of this built-in Beacon effect.
    pub const fn registry_key(self) -> &'static str {
        match self {
            Self::Speed => "minecraft:speed",
            Self::Haste => "minecraft:haste",
            Self::Resistance => "minecraft:resistance",
            Self::JumpBoost => "minecraft:jump_boost",
            Self::Strength => "minecraft:strength",
            Self::Regeneration => "minecraft:regeneration",
        }
    }

    /// Numeric raw ID in the built-in Vanilla 1.21.1 minecraft:mob_effect registry.
    /// This is a static registry, not a dynamic registry_data payload.
    pub const fn vanilla_1_21_1_registry_id(self) -> i32 {
        match self {
            Self::Speed => 0,
            Self::Haste => 2,
            Self::Resistance => 10,
            Self::JumpBoost => 7,
            Self::Strength => 4,
            Self::Regeneration => 9,
        }
    }

    fn minimum_level(self) -> i16 {
        match self {
            Self::Speed | Self::Haste => 1,
            Self::Resistance | Self::JumpBoost => 2,
            Self::Strength => 3,
            Self::Regeneration => 4,
        }
    }

    fn can_be_secondary_of(self, primary: Self, beacon_level: i16) -> bool {
        beacon_level >= 4 && self == primary
    }
}

/// A server-authoritative Lectern screen action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LecternButton {
    PreviousPage,
    NextPage,
    TakeBook,
    /// Jump to a zero-based page index. The server clamps it to the book's page range.
    JumpToPage(u32),
}

impl LecternButton {
    fn protocol_button_id(self) -> Result<i32, ClientRuntimeError> {
        match self {
            Self::PreviousPage => Ok(1),
            Self::NextPage => Ok(2),
            Self::TakeBook => Ok(3),
            Self::JumpToPage(page) => i32::try_from(page)
                .ok()
                .and_then(|page| page.checked_add(100))
                .ok_or(ClientRuntimeError::InvalidLecternPage(page)),
        }
    }
}

#[derive(Debug, Error)]
pub enum ClientRuntimeError {
    #[error(transparent)]
    Connection(#[from] ConnectionError),
    #[error(transparent)]
    State(#[from] ClientStateError),
    #[error("failed to apply inbound packet {packet_name}: {source}")]
    PacketState {
        packet_name: String,
        #[source]
        source: ClientStateError,
    },
    #[error(transparent)]
    Inventory(#[from] InventoryRuntimeError),
    #[error(transparent)]
    World(#[from] ClientWorldError),
    #[error(transparent)]
    MiningAdapter(#[from] MiningAdapterError),
    #[error(transparent)]
    MiningBreak(#[from] MiningBreakError),
    #[error("player inventory has not received its complete authoritative window-0 sync")]
    PlayerInventoryNotSynchronized,
    #[error(
        "player position/ground state has not been initialized by movement or server correction"
    )]
    PlayerPositionUnavailable,
    #[error("predicted player vertical velocity must be finite")]
    InvalidVerticalVelocity,
    #[error("selected hotbar slot {0} has no available synchronized item stack")]
    SelectedHotbarItemUnavailable(u8),
    #[error("block at {0:?} is not present in the loaded world state")]
    MiningBlockUnavailable(BlockPos),
    #[error("hotbar slot must be in 0..=8, got {0}")]
    InvalidHotbarSlot(u8),
    #[error("selected hotbar slot has not synchronized yet")]
    SelectedHotbarSlotUnavailable,
    #[error("Stonecutter recipe index {index} is outside the available range 0..{available}")]
    InvalidStonecutterRecipeIndex { index: usize, available: usize },
    #[error("Lectern page index {0} exceeds the protocol button range")]
    InvalidLecternPage(u32),
    #[error("Beacon properties have not synchronized yet")]
    BeaconPropertiesUnavailable,
    #[error("Crafter properties have not synchronized yet")]
    CrafterPropertiesUnavailable,
    #[error("Crafter input slot {0} has not synchronized its enabled state yet")]
    CrafterSlotStateUnavailable(u8),
    #[error("Crafter input slot must be in 0..=8, got {0}")]
    InvalidCrafterSlot(u8),
    #[error("Crafter input slot {0} is occupied and cannot change enabled state")]
    CrafterSlotOccupied(u8),
    #[error("Beacon payment slot must contain exactly one valid payment item")]
    BeaconPaymentRequired,
    #[error("Beacon payment item tag has not synchronized yet")]
    BeaconPaymentKnowledgeUnavailable,
    #[error("Beacon effect {effect:?} requires level {required_level}, current level is {level}")]
    BeaconPrimaryEffectLevel {
        effect: BeaconEffect,
        required_level: i16,
        level: i16,
    },
    #[error("Beacon secondary effect {0:?} is not available at this Beacon level")]
    InvalidBeaconSecondaryEffect(BeaconEffect),
    #[error("movement cannot be sent before the local player has joined")]
    MissingPlayerEntityId,
    #[error("source inventory slot {0} does not exist in the active screen")]
    InvalidMoveSourceSlot(i16),
    #[error("source inventory slot {0} is empty")]
    EmptyMoveSourceSlot(i16),
    #[error("source inventory slot {0} cannot be taken")]
    SourceSlotCannotBeTaken(i16),
    #[error("hotbar slot {0} is occupied; move does not overwrite items")]
    HotbarSlotOccupied(u8),
    #[error("hotbar slot {0} is unavailable in the active screen")]
    HotbarSlotUnavailable(u8),
    #[error("source slot is already hotbar slot {0}")]
    SourceAlreadyInHotbar(u8),
    #[error("collecting matching items requires a non-empty cursor stack")]
    EmptyCursorForPickupAll,
    #[error(
        "inventory state has a partial correction; wait for a full authoritative window snapshot"
    )]
    InventoryResyncRequired,
    #[error("cannot close the active container while the cursor carries an item; place it first")]
    ContainerCursorNotEmpty,
    #[error("collecting matching items requires an empty slot in the active screen, got {0}")]
    InvalidPickupAllAnchor(i16),
    #[error("server position correction is missing or has invalid field {0}")]
    InvalidPositionCorrectionField(&'static str),
}

fn decode_position_correction(data: &Value) -> Result<PositionCorrection, ClientRuntimeError> {
    let read_f64 = |field: &'static str| {
        data.get(field)
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .ok_or(ClientRuntimeError::InvalidPositionCorrectionField(field))
    };
    let read_f32 = |field: &'static str| {
        data.get(field)
            .and_then(Value::as_f64)
            .map(|value| value as f32)
            .filter(|value| value.is_finite())
            .ok_or(ClientRuntimeError::InvalidPositionCorrectionField(field))
    };
    let teleport_id = data
        .get("teleportId")
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .ok_or(ClientRuntimeError::InvalidPositionCorrectionField(
            "teleportId",
        ))?;
    let flags = data
        .get("flags")
        .and_then(Value::as_object)
        .ok_or(ClientRuntimeError::InvalidPositionCorrectionField("flags"))?;
    let read_flag = |field: &'static str| {
        flags
            .get(field)
            .and_then(Value::as_bool)
            .ok_or(ClientRuntimeError::InvalidPositionCorrectionField("flags"))
    };

    Ok(PositionCorrection {
        x: read_f64("x")?,
        y: read_f64("y")?,
        z: read_f64("z")?,
        yaw: read_f32("yaw")?,
        pitch: read_f32("pitch")?,
        teleport_id,
        flags: RelativePositionFlags {
            x: read_flag("x")?,
            y: read_flag("y")?,
            z: read_flag("z")?,
            yaw: read_flag("yaw")?,
            pitch: read_flag("pitch")?,
        },
    })
}

/// Return the active window eligible for a client-initiated close.
///
/// Vanilla does not echo a client's own close-window packet. Before sending,
/// ensure the carried stack is empty: closing a ScreenHandler with an item on
/// the cursor can cause Vanilla to drop that stack as part of onClosed().
fn active_window_to_close(
    inventory: &crate::player::inventory_runtime::InventoryRuntime,
) -> Result<Option<u8>, ClientRuntimeError> {
    let Some(window_id) = inventory.opened_window_id() else {
        return Ok(None);
    };
    if !inventory.cursor().is_empty() {
        return Err(ClientRuntimeError::ContainerCursorNotEmpty);
    }
    Ok(Some(window_id))
}

/// Validate a non-destructive move into an empty hotbar slot.
///
/// ScreenHandler containers append the player's 36 inventory slots at the end;
/// the hotbar is therefore the final nine slots, independent of container size.
/// Window 0 uses the fixed player-inventory screen layout.
fn validate_move_inventory_to_hotbar(
    inventory: &InventoryRuntime,
    source_slot: i16,
    hotbar_slot: u8,
) -> Result<(), ClientRuntimeError> {
    if hotbar_slot > 8 {
        return Err(ClientRuntimeError::InvalidHotbarSlot(hotbar_slot));
    }

    let source_index = usize::try_from(source_slot)
        .map_err(|_| ClientRuntimeError::InvalidMoveSourceSlot(source_slot))?;
    let (slots, rules, visible_hotbar_slot) = if let Some(window_id) = inventory.opened_window() {
        let window = inventory
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        let hotbar_base = window
            .container
            .slots
            .len()
            .checked_sub(9)
            .ok_or(ClientRuntimeError::InvalidMoveSourceSlot(source_slot))?;
        (
            &window.container.slots,
            &window.container.rules,
            hotbar_base + hotbar_slot as usize,
        )
    } else {
        (
            &inventory.player().slots,
            &inventory.player().rules,
            36 + hotbar_slot as usize,
        )
    };

    if source_index == visible_hotbar_slot {
        return Err(ClientRuntimeError::SourceAlreadyInHotbar(hotbar_slot));
    }
    let source = slots
        .get(source_index)
        .ok_or(ClientRuntimeError::InvalidMoveSourceSlot(source_slot))?;
    if source.is_empty() {
        return Err(ClientRuntimeError::EmptyMoveSourceSlot(source_slot));
    }
    if !rules.get(source_index).is_some_and(|rule| rule.can_take) {
        return Err(ClientRuntimeError::SourceSlotCannotBeTaken(source_slot));
    }

    let target = slots
        .get(visible_hotbar_slot)
        .ok_or(ClientRuntimeError::HotbarSlotUnavailable(hotbar_slot))?;
    if !target.is_empty()
        || !inventory
            .hotbar_slot(hotbar_slot)
            .is_some_and(|stack| stack.is_empty())
    {
        return Err(ClientRuntimeError::HotbarSlotOccupied(hotbar_slot));
    }
    Ok(())
}

/// A usable client-side runtime for the pinned vanilla 1.21.1 protocol.
///
/// This is deliberately a single-reader facade: `next_update` requires
/// exclusive access, reads one packet, applies it to `ClientState`, and
/// acknowledges any Login/Configuration/Play phase transition before another
/// packet can be read. Outbound sends use the connection's bounded writer queue.
pub struct ClientRuntime {
    connection: MinecraftConnection,
    state: ClientState,
    kinematics: PlayerKinematics,
    movement_tracker: MovementTracker,
    interaction_sequence: PendingUpdateSequence,
    mining_tracker: MiningTracker,
    selected_slot_tracker: SelectedSlotTracker,
    has_authoritative_position: bool,
}

impl ClientRuntime {
    /// Open a TCP connection and compile the built-in 1.21.1 protocol schema.
    pub async fn connect(host: &str, port: u16) -> Result<Self, ClientRuntimeError> {
        Ok(Self {
            connection: MinecraftConnection::connect(host, port).await?,
            state: ClientState::new(),
            kinematics: PlayerKinematics::default(),
            movement_tracker: MovementTracker::default(),
            interaction_sequence: PendingUpdateSequence::new(),
            mining_tracker: MiningTracker::default(),
            selected_slot_tracker: SelectedSlotTracker::default(),
            has_authoritative_position: false,
        })
    }

    /// Begin the vanilla handshake and Login Start exchange.
    ///
    /// The caller supplies the UUID; authentication and UUID acquisition are
    /// intentionally outside this transport/runtime layer.
    pub async fn begin_login(
        &mut self,
        server_host: &str,
        server_port: u16,
        username: &str,
        player_uuid: &str,
    ) -> Result<(), ClientRuntimeError> {
        self.connection
            .begin_login(server_host, server_port, username, player_uuid)
            .await?;
        Ok(())
    }

    /// Receive and apply exactly one packet.
    ///
    /// The returned packet remains available to the caller for application
    /// policy (cookies, keep-alives, resource packs, extension payloads, etc.).
    /// Protocol phase transitions are acknowledged automatically and in order.
    pub async fn next_update(&mut self) -> Result<Option<ClientPacketUpdate>, ClientRuntimeError> {
        let Some(packet) = self.connection.recv_packet().await? else {
            return Ok(None);
        };

        // There is no explicit per-click acknowledgement in protocol 767.
        // Expire optimistic actions when the ordered reader next receives data;
        // a subsequent full container snapshot can still restore a safe state.
        self.state
            .inventory_mut()
            .expire_pending_actions(Instant::now());

        let packet_name = packet
            .name
            .clone()
            .unwrap_or_else(|| format!("unknown packet id {}", packet.id));
        let previous_vehicle_id = self.state.player().vehicle_id();
        let update = self.state.apply_inbound(&packet).map_err(|source| {
            ClientRuntimeError::PacketState {
                packet_name,
                source,
            }
        })?;

        // Entity Velocity targets the local player too. While mounted, movement
        // packets must use the vehicle's velocity rather than stale player motion.
        if self.state.player().vehicle_id().is_none()
            && update == ClientUpdate::Player(crate::player::state::PlayerUpdate::VelocityChanged)
            && let Some([velocity_x, velocity_y, velocity_z]) = self.state.player().velocity()
        {
            self.kinematics.movement.velocity_x = velocity_x;
            self.kinematics.velocity_y = velocity_y;
            self.kinematics.movement.velocity_z = velocity_z;
        }
        sync_vehicle_kinematics(
            &self.state,
            &mut self.kinematics,
            previous_vehicle_id,
            packet.name.as_deref(),
            packet.data.as_ref(),
        );

        if packet.state == ProtocolState::Play && packet.name.as_deref() == Some("respawn") {
            self.has_authoritative_position = false;
        }

        if let ClientUpdate::Entity(EntityUpdate::ItemStackChanged { entity_id }) = update {
            // Copy the tracked payload before mutably borrowing inventory state.
            // EntityStore and InventoryRuntime are separate owned subsystems.
            let item_entity = self
                .state
                .entities()
                .store()
                .get(entity_id)
                .and_then(|entity| {
                    entity
                        .item_stack
                        .clone()
                        .map(|stack| (stack, entity.transform.position))
                });
            if let Some((stack, entity_position)) = item_entity {
                let movement = self.kinematics.movement;
                let inventory = self.state.inventory_mut();
                // Lifecycle tracking does not require player position. Drop
                // prediction matching remains gated on an authoritative one.
                inventory.track_item_entity_stack(entity_id, &stack);
                if self.has_authoritative_position {
                    inventory.observe_item_entity_stack(
                        entity_id,
                        &stack,
                        entity_position,
                        [movement.x, movement.y, movement.z],
                        Instant::now(),
                    );
                }
            }
        }

        // Vanilla handles Player Position And Look corrections inside the
        // single ordered network reader. It applies relative flags, sends
        // Teleport Confirm, then sends the full position acknowledgement
        // before processing another inbound packet. The server gates block
        // interaction while this teleport confirmation is outstanding.
        let position_correction =
            if packet.state == ProtocolState::Play && packet.name.as_deref() == Some("position") {
                let data = packet.data.as_ref().ok_or(
                    ClientRuntimeError::InvalidPositionCorrectionField("packet body"),
                )?;
                let correction = decode_position_correction(data)?;
                let response = correction.apply(self.kinematics);
                for (name, payload) in response.ordered_payloads() {
                    self.connection.send_packet(name, &payload).await?;
                }
                self.kinematics = response.state;
                self.movement_tracker.reset(response.state.movement);
                self.has_authoritative_position = true;
                Some(response)
            } else {
                None
            };

        let acknowledged_transition = if self.connection.pending_transition().is_some() {
            Some(self.connection.acknowledge_transition().await?)
        } else {
            None
        };

        Ok(Some(ClientPacketUpdate {
            packet,
            update,
            acknowledged_transition,
            position_correction,
        }))
    }

    /// Send a named packet in the current outbound protocol phase.
    pub async fn send_packet(&self, name: &str, data: &Value) -> Result<(), ClientRuntimeError> {
        self.connection.send_packet(name, data).await?;
        Ok(())
    }

    /// Close the active non-player ScreenHandler as a normal Vanilla client.
    ///
    /// Protocol 767 does not send a close-window echo for client-initiated
    /// closes, so a speculative inventory copy is prepared first, the packet
    /// is written, and only then is the local inventory state committed.
    /// A non-empty carried stack is rejected because vanilla closing can drop it.
    pub async fn close_active_window(&mut self) -> Result<Option<u8>, ClientRuntimeError> {
        let Some(window_id) = active_window_to_close(self.state.inventory())? else {
            return Ok(None);
        };
        let packet = serde_json::json!({ "windowId": window_id });
        let mut predicted_inventory = self.state.inventory().clone();
        predicted_inventory.apply_packet("close_window", &packet)?;

        self.connection.send_packet("close_window", &packet).await?;
        *self.state.inventory_mut() = predicted_inventory;
        Ok(Some(window_id))
    }

    /// Predict and send one inventory click.
    ///
    /// The inventory snapshot is cloned first. The predicted copy is committed
    /// only after the bounded writer confirms that the complete frame was
    /// written to the TCP socket. This prevents local prediction from changing
    /// when packet encoding, queueing, or socket writing fails.
    ///
    /// A successful return is **not** server acceptance. The next authoritative
    /// `window_items` / `set_slot` packets remain responsible for reconciliation.
    pub async fn click_inventory(
        &mut self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        quick_move_targets: &[usize],
    ) -> Result<ClickPacket, ClientRuntimeError> {
        let (packet, _) = self
            .click_inventory_tracked(slot, button, action, creative, quick_move_targets)
            .await?;
        Ok(packet)
    }

    /// Predict and send one inventory click while retaining its reconciliation ID.
    ///
    /// The returned ID is present only when the prediction has an observable
    /// slot/cursor/drop transition. After the caller continues driving next_update,
    /// the corresponding event can be retrieved through
    /// take_inventory_action_events. This does not create an acknowledgement the
    /// protocol lacks: events are emitted only from authoritative server updates,
    /// window invalidation, or the bounded timeout.
    ///
    /// The method deliberately does not read inbound packets itself. The runtime
    /// has one ordered reader and callers must still process control packets such
    /// as keep-alives, cookies and resource-pack requests.
    pub async fn click_inventory_tracked(
        &mut self,
        slot: i16,
        button: i8,
        action: SlotClickAction,
        creative: bool,
        quick_move_targets: &[usize],
    ) -> Result<(ClickPacket, Option<u64>), ClientRuntimeError> {
        if self.state.inventory().needs_authoritative_resync() {
            return Err(ClientRuntimeError::InventoryResyncRequired);
        }
        let (mut predicted, packet) = self.state.inventory().predict_click_with_crafting(
            slot,
            button,
            action,
            creative,
            quick_move_targets,
            CraftingPredictionContext {
                recipes: self.state.recipes(),
                selected_hotbar_slot: self.state.player().selected_hotbar_slot(),
            },
        )?;

        let action_id = predicted.register_predicted_action(self.state.inventory(), &packet)?;

        self.connection
            .send_packet(packet.packet_name(), &packet.payload())
            .await?;

        *self.state.inventory_mut() = predicted;
        Ok((packet, action_id))
    }

    /// Shift-click a slot using the active vanilla ScreenHandler's rules.
    ///
    /// Supported handlers currently include generic containers, Hopper,
    /// Shulker Box, Anvil, Beacon, Brewing Stand, Enchanting Table, Merchant,
    /// Loom, Cartography Table, Lectern, Stonecutter, Furnace, Blast Furnace
    /// and Smoker.
    /// Furnace and Stonecutter player-source routes require synchronized
    /// recipe knowledge; unsupported or incomplete menu knowledge returns an
    /// error instead of guessing. The returned packet confirms only the local
    /// socket write; the server remains authoritative.
    pub async fn quick_move_inventory_slot(
        &mut self,
        source_slot: i16,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        let targets = self.state.quick_move_inventory_targets(source_slot)?;
        self.click_inventory(source_slot, 0, SlotClickAction::QuickMove, false, &targets)
            .await
    }

    /// Select a server-declared Stonecutter recipe by its button index.
    ///
    /// The 1.21.1 protocol reuses the legacy `enchant_item` packet shape
    /// (windowId + enchantment varint) for ScreenHandler button clicks. This
    /// method sends that button click without predicting the result slot;
    /// the server's property/window updates remain authoritative.
    pub async fn select_stonecutter_recipe(
        &mut self,
        recipe_index: usize,
    ) -> Result<(), ClientRuntimeError> {
        let window_id = self
            .state
            .inventory()
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let candidates = self.state.stonecutter_recipe_candidates()?;
        if recipe_index >= candidates.len() {
            return Err(ClientRuntimeError::InvalidStonecutterRecipeIndex {
                index: recipe_index,
                available: candidates.len(),
            });
        }
        let button_id = i32::try_from(recipe_index).map_err(|_| {
            ClientRuntimeError::InvalidStonecutterRecipeIndex {
                index: recipe_index,
                available: candidates.len(),
            }
        })?;
        self.connection
            .send_packet(
                "enchant_item",
                &serde_json::json!({
                    "windowId": window_id,
                    "enchantment": button_id
                }),
            )
            .await?;
        Ok(())
    }

    /// Set the primary and optional secondary effect of an open Beacon.
    /// Payment consumption and property changes remain server-authoritative.
    pub async fn set_beacon_effects(
        &mut self,
        primary: BeaconEffect,
        secondary: Option<BeaconEffect>,
    ) -> Result<(), ClientRuntimeError> {
        let properties = self
            .state
            .beacon_properties()?
            .ok_or(ClientRuntimeError::BeaconPropertiesUnavailable)?;
        if properties.level < primary.minimum_level() {
            return Err(ClientRuntimeError::BeaconPrimaryEffectLevel {
                effect: primary,
                required_level: primary.minimum_level(),
                level: properties.level,
            });
        }
        if let Some(effect) = secondary
            && !effect.can_be_secondary_of(primary, properties.level)
        {
            return Err(ClientRuntimeError::InvalidBeaconSecondaryEffect(effect));
        }

        let window_id = self
            .state
            .inventory()
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .state
            .inventory()
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        let payment = window
            .container
            .slots
            .first()
            .ok_or(ClientRuntimeError::BeaconPaymentRequired)?;
        let payment_items = self
            .state
            .world()
            .registries()
            .tag("minecraft:item", "minecraft:beacon_payment_items")
            .ok_or(ClientRuntimeError::BeaconPaymentKnowledgeUnavailable)?;
        if payment.count != 1 || !payment_items.contains(&payment.item_id) {
            return Err(ClientRuntimeError::BeaconPaymentRequired);
        }

        let primary_id = primary.vanilla_1_21_1_registry_id();
        let secondary_id = secondary.map(BeaconEffect::vanilla_1_21_1_registry_id);

        self.connection
            .send_packet(
                "set_beacon_effect",
                &serde_json::json!({
                    "primary_effect": primary_id,
                    "secondary_effect": secondary_id
                }),
            )
            .await?;
        Ok(())
    }

    /// Read the active Beacon's synchronized level and selected effect IDs.
    pub fn beacon_properties(
        &self,
    ) -> Result<Option<crate::client::BeaconProperties>, ClientRuntimeError> {
        Ok(self.state.beacon_properties()?)
    }

    /// Set one of the nine Crafter input slots to enabled/disabled.
    /// The server only accepts state changes for empty input slots; this method
    /// checks that invariant locally and waits for property packets to confirm.
    pub async fn set_crafter_slot_enabled(
        &mut self,
        slot: u8,
        enabled: bool,
    ) -> Result<(), ClientRuntimeError> {
        if slot >= 9 {
            return Err(ClientRuntimeError::InvalidCrafterSlot(slot));
        }
        let current_enabled = self
            .state
            .crafter_slot_enabled(slot)?
            .ok_or(ClientRuntimeError::CrafterSlotStateUnavailable(slot))?;
        let window_id = self
            .state
            .inventory()
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let window = self
            .state
            .inventory()
            .window(window_id)
            .ok_or(InventoryRuntimeError::MissingActiveWindow(window_id))?;
        if !window.container.slots[usize::from(slot)].is_empty() {
            return Err(ClientRuntimeError::CrafterSlotOccupied(slot));
        }
        if current_enabled == enabled {
            return Ok(());
        }
        self.connection
            .send_packet(
                "set_slot_state",
                &serde_json::json!({
                    "slot_id": i32::from(slot),
                    "window_id": i32::from(window_id),
                    "state": enabled
                }),
            )
            .await?;
        Ok(())
    }

    /// Return one active Crafter input slot's server-synchronized enabled state.
    /// This remains available as soon as that slot's property arrives, without
    /// waiting for the other eight slots or the triggered property.
    pub fn crafter_slot_enabled(&self, slot: u8) -> Result<Option<bool>, ClientRuntimeError> {
        Ok(self.state.crafter_slot_enabled(slot)?)
    }

    /// Return the active Crafter's authoritative ten handler properties.
    pub fn crafter_properties(
        &self,
    ) -> Result<Option<crate::client::CrafterProperties>, ClientRuntimeError> {
        Ok(self.state.crafter_properties()?)
    }

    /// Send a Lectern page/book action through Vanilla's ScreenHandler button packet.
    /// The page property and book slot remain server-authoritative; this method
    /// deliberately performs no local page-count or item-removal prediction.
    pub async fn click_lectern_button(
        &mut self,
        button: LecternButton,
    ) -> Result<(), ClientRuntimeError> {
        // Validate that the active handler is the expected one-slot Lectern.
        // A missing page property is acceptable: the authoritative update may
        // arrive after the open-screen packet.
        let _ = self.state.lectern_page()?;
        let window_id = self
            .state
            .inventory()
            .opened_window_id()
            .ok_or(InventoryRuntimeError::NoActiveWindow)?;
        let button_id = button.protocol_button_id()?;
        self.connection
            .send_packet(
                "enchant_item",
                &serde_json::json!({
                    "windowId": window_id,
                    "enchantment": button_id
                }),
            )
            .await?;
        Ok(())
    }

    /// Return the active Lectern's authoritative zero-based page, if synchronized.
    pub fn lectern_page(&self) -> Result<Option<i16>, ClientRuntimeError> {
        Ok(self.state.lectern_page()?)
    }

    /// Select one of the nine hotbar slots using the vanilla Set Carried Item packet.
    ///
    /// The local selected-slot snapshot is updated only after the packet frame
    /// has been written. A later server correction can still replace it through
    /// the ordinary held_item_slot packet handler.
    pub async fn select_hotbar_slot(&mut self, slot: u8) -> Result<(), ClientRuntimeError> {
        if slot > 8 {
            return Err(ClientRuntimeError::InvalidHotbarSlot(slot));
        }
        let current = self.state.player().selected_hotbar_slot();
        if current != Some(slot) || self.selected_slot_tracker.last_sent() != Some(slot) {
            self.connection
                .send_packet(
                    "held_item_slot",
                    &serde_json::json!({ "slotId": i16::from(slot) }),
                )
                .await?;
            let _ = self.selected_slot_tracker.update(slot);
        }
        self.state.player_mut().set_selected_hotbar_slot(slot);
        Ok(())
    }

    /// Synchronize the selected slot before an interaction, matching
    /// ClientPlayerInteractionManager.syncSelectedSlot in Vanilla 1.21.1.
    async fn sync_selected_hotbar_slot(&mut self) -> Result<(), ClientRuntimeError> {
        let slot = self
            .state
            .player()
            .selected_hotbar_slot()
            .ok_or(ClientRuntimeError::SelectedHotbarSlotUnavailable)?;
        if self.selected_slot_tracker.last_sent() != Some(slot) {
            self.connection
                .send_packet(
                    "held_item_slot",
                    &serde_json::json!({ "slotId": i16::from(slot) }),
                )
                .await?;
            let _ = self.selected_slot_tracker.update(slot);
        }
        Ok(())
    }

    fn mining_block_state_id(&self, position: BlockPos) -> Result<i32, ClientRuntimeError> {
        self.state
            .world()
            .block_state(BlockPosition::new(position.x, position.y, position.z))?
            .ok_or(ClientRuntimeError::MiningBlockUnavailable(position))
    }

    fn mining_break_context_for_state(
        &self,
        block_state_id: i32,
        submerged: bool,
    ) -> Result<MiningBreakContext, ClientRuntimeError> {
        if !self.has_authoritative_position {
            return Err(ClientRuntimeError::PlayerPositionUnavailable);
        }
        if !self.state.inventory().player_inventory_synced() {
            return Err(ClientRuntimeError::PlayerInventoryNotSynchronized);
        }
        let selected_slot = self
            .state
            .player()
            .selected_hotbar_slot()
            .ok_or(ClientRuntimeError::SelectedHotbarSlotUnavailable)?;
        let held_stack = self.state.inventory().hotbar_slot(selected_slot).ok_or(
            ClientRuntimeError::SelectedHotbarItemUnavailable(selected_slot),
        )?;

        Ok(build_vanilla_mining_break_context(
            block_state_id,
            held_stack,
            self.state.player(),
            self.state.world().registries(),
            submerged,
            self.kinematics.movement.on_ground,
        )?)
    }

    /// Build the exact Vanilla 1.21.1 mining formula inputs for a loaded block.
    ///
    /// The block state, selected hotbar stack, mining attributes/effects, and
    /// tool-required flag are sourced from synchronized client state. Submerged
    /// remains explicit because the current world model does not expose fluid
    /// occupancy yet. Ground state comes from the latest initialized local
    /// kinematics sample; callers must drive movement/correction first.
    pub fn mining_break_context(
        &self,
        position: BlockPos,
        submerged: bool,
    ) -> Result<MiningBreakContext, ClientRuntimeError> {
        let block_state_id = self.mining_block_state_id(position)?;
        self.mining_break_context_for_state(block_state_id, submerged)
    }

    /// Start mining using the current world block, inventory and player state.
    ///
    /// This resolves the per-tick delta internally. It still deliberately leaves
    /// targeting, reach, world-border, adventure-mode and line-of-sight checks
    /// to the caller; unknown/unloaded block or inventory data fails closed.
    pub async fn start_mining_block_vanilla(
        &mut self,
        position: BlockPos,
        face: Face,
        mode: MiningMode,
        submerged: bool,
    ) -> Result<MiningUpdate, ClientRuntimeError> {
        let block_state_id = self.mining_block_state_id(position)?;
        let is_air = vanilla_block_is_air(block_state_id)
            .ok_or(MiningAdapterError::UnknownBlockState(block_state_id))?;
        let break_delta = if is_air || mode == MiningMode::Creative {
            // Creative attackBlock bypasses survival mining-speed calculation.
            0.0
        } else {
            self.mining_break_context_for_state(block_state_id, submerged)?
                .calculate_delta()?
        };
        self.start_mining_block(position, face, mode, is_air, break_delta)
            .await
    }

    /// Advance one mining tick from the latest server-synchronized block and
    /// item state. No active target is a no-op. An air transition clears the
    /// local mining tracker without fabricating a break delta.
    pub async fn tick_mining_block_vanilla(
        &mut self,
        submerged: bool,
    ) -> Result<MiningUpdate, ClientRuntimeError> {
        let Some(position) = self.mining_tracker.target() else {
            return Ok(MiningUpdate::default());
        };
        let block_state_id = self.mining_block_state_id(position)?;
        let is_air = vanilla_block_is_air(block_state_id)
            .ok_or(MiningAdapterError::UnknownBlockState(block_state_id))?;
        let break_delta = if is_air {
            0.0
        } else {
            self.mining_break_context_for_state(block_state_id, submerged)?
                .calculate_delta()?
        };
        self.tick_mining_block(is_air, break_delta).await
    }

    /// Begin a Vanilla block-breaking action. Reach, world-border, adventure
    /// restrictions, and the block's real per-tick break delta are supplied by
    /// the caller from the current world/player/tool snapshot.
    pub async fn start_mining_block(
        &mut self,
        position: crate::player::interaction::BlockPos,
        face: crate::player::interaction::Face,
        mode: MiningMode,
        is_air: bool,
        break_delta: f32,
    ) -> Result<MiningUpdate, ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let update = self.mining_tracker.start(
            &mut self.interaction_sequence,
            position,
            face,
            mode,
            is_air,
            break_delta,
        );
        self.send_mining_packets(&update.packets).await?;
        Ok(update)
    }

    /// Advance one local mining tick. Vanilla sends no continue packet; only
    /// the terminal STOP action is sent when accumulated progress reaches 1.
    pub async fn tick_mining_block(
        &mut self,
        is_air: bool,
        break_delta: f32,
    ) -> Result<MiningUpdate, ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let update = self
            .mining_tracker
            .tick(&mut self.interaction_sequence, is_air, break_delta);
        self.send_mining_packets(&update.packets).await?;
        Ok(update)
    }

    /// Abort the active mining target. Vanilla's ABORT packet uses sequence 0
    /// and the downward face, independently of the sequenced START/STOP actions.
    pub async fn cancel_mining_block(&mut self) -> Result<MiningUpdate, ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let update = self.mining_tracker.cancel();
        self.send_mining_packets(&update.packets).await?;
        Ok(update)
    }

    async fn send_mining_packets(&self, packets: &[DigPacket]) -> Result<(), ClientRuntimeError> {
        for packet in packets {
            self.connection
                .send_packet(packet.packet_name(), &packet.payload())
                .await?;
        }
        Ok(())
    }

    /// Send a sequenced block-use action after the caller has ray-targeted the
    /// block and checked reach, border, game mode, and interaction constraints.
    pub async fn interact_block(&mut self, action: BlockUse) -> Result<(), ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let payload = action.payload(&mut self.interaction_sequence);
        self.connection
            .send_packet(action.packet_name(), &payload)
            .await?;
        Ok(())
    }

    /// Send a sequenced item-use action. The caller supplies the hand and the
    /// authoritative player rotation; item cooldown and local item prediction
    /// remain separate state-layer responsibilities.
    pub async fn use_item(&mut self, action: ItemUse) -> Result<(), ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let payload = action.payload(&mut self.interaction_sequence);
        self.connection
            .send_packet(action.packet_name(), &payload)
            .await?;
        Ok(())
    }

    /// Send an entity interaction/attack packet. Entity targeting and reach
    /// validation are performed by the caller against ClientState.entities().
    pub async fn interact_entity(
        &mut self,
        entity_id: i32,
        action: EntityInteraction,
        sneaking: bool,
    ) -> Result<(), ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let payload = action.payload(entity_id, sneaking);
        self.connection
            .send_packet(action.packet_name(), &payload)
            .await?;
        Ok(())
    }

    /// Stop using the active item through Vanilla's RELEASE_USE_ITEM action.
    pub async fn stop_using_item(&mut self) -> Result<(), ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let payload = PlayerAction::ReleaseUseItem.payload();
        self.connection.send_packet("block_dig", &payload).await?;
        Ok(())
    }

    /// Swap the selected main-hand stack with the offhand using Vanilla's
    /// SWAP_ITEM_WITH_OFFHAND player action. The server's subsequent slot
    /// updates remain authoritative; this method only confirms the packet write.
    pub async fn swap_item_with_offhand(&mut self) -> Result<(), ClientRuntimeError> {
        self.sync_selected_hotbar_slot().await?;
        let payload = PlayerAction::SwapItemWithOffhand.payload();
        self.connection.send_packet("block_dig", &payload).await?;
        Ok(())
    }

    /// Swap a visible container slot with a hotbar slot using one vanilla
    /// number-key inventory action. This is the semantic operation exposed to
    /// agents; it does not emulate mouse dragging or Quick Craft.
    ///
    /// `source_slot` is indexed in the currently open ScreenHandler. The
    /// hotbar index is 0..=8 and is translated to the vanilla Swap button.
    /// As with `click_inventory`, the returned packet only confirms the local
    /// write; server packets remain authoritative for acceptance/reconciliation.
    pub async fn swap_inventory_with_hotbar(
        &mut self,
        source_slot: i16,
        hotbar_slot: u8,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        if hotbar_slot > 8 {
            return Err(ClientRuntimeError::InvalidHotbarSlot(hotbar_slot));
        }
        self.click_inventory(
            source_slot,
            hotbar_slot as i8,
            SlotClickAction::Swap,
            false,
            &[],
        )
        .await
    }

    /// Move a stack into an empty hotbar slot without replacing existing items.
    ///
    /// This is a guarded vanilla number-key Swap: the source must be non-empty,
    /// takeable, and distinct from the target; the destination must be empty
    /// and insertable. Unlike `swap_inventory_with_hotbar`, this API refuses
    /// to exchange or overwrite an occupied hotbar slot.
    pub async fn move_inventory_to_hotbar(
        &mut self,
        source_slot: i16,
        hotbar_slot: u8,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        validate_move_inventory_to_hotbar(self.state.inventory(), source_slot, hotbar_slot)?;
        self.swap_inventory_with_hotbar(source_slot, hotbar_slot)
            .await
    }

    /// Drop exactly one item from a visible slot in the active ScreenHandler.
    ///
    /// This maps to the vanilla Throw click with button 0. The local prediction
    /// is committed after the outbound frame is written; server slot updates
    /// remain authoritative and may correct the prediction.
    pub async fn drop_one_inventory_item(
        &mut self,
        source_slot: i16,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        self.click_inventory(source_slot, 0, SlotClickAction::Throw, false, &[])
            .await
    }

    /// Drop the entire stack from a visible slot in the active ScreenHandler.
    ///
    /// This maps to the vanilla Throw click with button 1. It is deliberately
    /// distinct from dropping one item so an Agent must express the intended
    /// destructive scope explicitly.
    pub async fn drop_inventory_stack(
        &mut self,
        source_slot: i16,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        self.click_inventory(source_slot, 1, SlotClickAction::Throw, false, &[])
            .await
    }

    /// Collect matching stacks from the active ScreenHandler into the cursor.
    ///
    /// The cursor must already hold a non-empty stack, and the anchor slot
    /// must be empty. This is the semantic counterpart of vanilla PICKUP_ALL
    /// (left-button scan); it does not emulate timing or mouse events.
    /// The returned packet confirms only the local write, not server acceptance.
    pub async fn collect_matching_items(
        &mut self,
        empty_anchor_slot: i16,
    ) -> Result<ClickPacket, ClientRuntimeError> {
        let inventory = self.state.inventory();
        if inventory.cursor().is_empty() {
            return Err(ClientRuntimeError::EmptyCursorForPickupAll);
        }
        if empty_anchor_slot < 0 {
            return Err(ClientRuntimeError::InvalidPickupAllAnchor(
                empty_anchor_slot,
            ));
        }
        let anchor = if let Some(window_id) = inventory.opened_window() {
            inventory
                .window(window_id)
                .and_then(|window| window.container.slots.get(empty_anchor_slot as usize))
        } else {
            inventory.player().slots.get(empty_anchor_slot as usize)
        };
        if !anchor.is_some_and(|stack| stack.is_empty()) {
            return Err(ClientRuntimeError::InvalidPickupAllAnchor(
                empty_anchor_slot,
            ));
        }

        self.click_inventory(empty_anchor_slot, 0, SlotClickAction::PickupAll, false, &[])
            .await
    }

    /// Send an unknown or modded packet body in the current outbound phase.
    pub async fn send_raw_packet(
        &self,
        packet_id: i32,
        body: &[u8],
    ) -> Result<(), ClientRuntimeError> {
        self.connection.send_raw_packet(packet_id, body).await?;
        Ok(())
    }

    /// Apply one post-physics player sample and emit Vanilla 1.21.1 movement
    /// packets in order. Sprint/sneak edge commands precede the minimal movement
    /// packet selected by MovementTracker.
    ///
    /// This compatibility entry point preserves the last known vertical velocity.
    /// Callers that ran local physics should use the vertical-velocity variant
    /// below so all three velocity components advance with the predicted position.
    ///
    /// Position corrections rebase the tracker, so the next sample is compared
    /// against the server-corrected position rather than stale pre-correction
    /// coordinates. A successful return means all selected frames were written
    /// to the socket, not that the server accepted the movement.
    pub async fn update_movement(
        &mut self,
        sample: MovementSample,
    ) -> Result<MovementUpdate, ClientRuntimeError> {
        let velocity_y = self.kinematics.velocity_y;
        self.update_movement_with_vertical_velocity(sample, velocity_y)
            .await
    }

    /// Apply one post-physics movement sample and the matching predicted vertical
    /// velocity. MovementSample carries the packet-facing X/Z velocities; Y is
    /// stored separately in PlayerKinematics because vanilla movement packets
    /// do not transmit it. Keeping the local prediction in sync prevents the next
    /// navigation tick from combining a fresh position/XZ velocity with stale Y
    /// momentum.
    ///
    /// A later authoritative Entity Velocity or Position correction packet still
    /// replaces the predicted velocity components according to vanilla semantics.
    pub async fn update_movement_with_vertical_velocity(
        &mut self,
        mut sample: MovementSample,
        velocity_y: f64,
    ) -> Result<MovementUpdate, ClientRuntimeError> {
        if !velocity_y.is_finite() {
            return Err(ClientRuntimeError::InvalidVerticalVelocity);
        }
        let entity_id = self
            .state
            .player_entity_id()
            .ok_or(ClientRuntimeError::MissingPlayerEntityId)?;
        sync_movement_sample(
            &mut sample,
            &self.kinematics,
            self.state.player().vehicle_id().is_some(),
        );
        let mut next_tracker = self.movement_tracker.clone();
        let update = next_tracker.update(sample);

        for command in &update.commands {
            self.connection
                .send_packet("entity_action", &command.packet_payload(entity_id))
                .await?;
        }
        if let Some(movement) = update.movement {
            self.connection
                .send_packet(movement.packet_name(), &movement.payload())
                .await?;
        }

        self.movement_tracker = next_tracker;
        self.kinematics.movement = sample;
        self.kinematics.velocity_y = velocity_y;
        self.has_authoritative_position = true;
        Ok(update)
    }

    /// Whether a usable local player position sample has been initialized by
    /// movement or a server position correction. Default zero kinematics are not
    /// a valid starting position until this becomes true.
    #[inline]
    pub const fn has_authoritative_position(&self) -> bool {
        self.has_authoritative_position
    }

    /// Latest local kinematics after server position corrections.
    #[inline]
    pub const fn kinematics(&self) -> PlayerKinematics {
        self.kinematics
    }

    #[inline]
    pub fn state(&self) -> &ClientState {
        &self.state
    }

    #[inline]
    pub fn state_mut(&mut self) -> &mut ClientState {
        &mut self.state
    }

    /// Drain reconciled inventory world-drop predictions.
    pub fn take_inventory_drop_events(&mut self) -> Vec<PredictedDropEvent> {
        self.state.inventory_mut().take_drop_events()
    }

    /// IDs of inventory clicks still awaiting authoritative reconciliation.
    pub fn pending_inventory_action_ids(&self) -> Vec<u64> {
        self.state.inventory().pending_action_ids()
    }

    /// Drain inventory action outcomes from authoritative packets or timeout.
    ///
    /// Confirmed means every predicted slot/cursor field matched server state;
    /// Corrected means the server supplied a different authoritative value;
    /// Invalidated means the active window changed; Unconfirmed means the bounded
    /// observation deadline elapsed without conclusive server evidence. Draining
    /// also checks deadlines, so no further inbound packet is needed to observe
    /// Unconfirmed when the server sends no slot echo for a predicted action.
    pub fn take_inventory_action_events(&mut self) -> Vec<InventoryActionEvent> {
        self.state.inventory_mut().take_action_events()
    }

    #[inline]
    pub fn inbound_state(&self) -> ProtocolState {
        self.connection.inbound_state()
    }

    #[inline]
    pub fn outbound_state(&self) -> ProtocolState {
        self.connection.outbound_state()
    }

    #[inline]
    pub fn protocol_version(&self) -> i32 {
        self.connection.protocol_version()
    }
}

#[cfg(test)]
mod tests {
    use super::{active_window_to_close, sync_movement_sample, sync_vehicle_kinematics};
    use bytes::Bytes;
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    use crate::{
        client::ClientState,
        net::InboundPacket,
        player::{
            correction::PlayerKinematics,
            inventory_runtime::InventoryRuntime,
            movement::{MovementPacket, MovementSample, MovementTracker, PlayerCommand},
        },
        protocol::{
            FrameDecoder, Reader, Writer,
            codec::{decode_packet, encode_packet},
            encode_frame,
            schema::{Direction, ProtocolSchema, ProtocolState},
        },
        runtime::{ClientRuntime, ClientRuntimeError, validate_move_inventory_to_hotbar},
        session::SessionAction,
    };

    fn inventory_for_move(
        source_slot: usize,
        source_count: i32,
        hotbar_slot: usize,
        hotbar_count: i32,
    ) -> InventoryRuntime {
        let mut inventory = InventoryRuntime::default();
        let mut items = vec![json!({ "itemCount": 0 }); 46];
        if source_count > 0 {
            items[source_slot] = json!({ "itemCount": source_count, "itemId": 1 });
        }
        if hotbar_count > 0 {
            items[36 + hotbar_slot] = json!({ "itemCount": hotbar_count, "itemId": 2 });
        }
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 0,
                    "stateId": 1,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();
        inventory
    }

    fn server_frame(
        schema: &ProtocolSchema,
        state: ProtocolState,
        name: &str,
        data: &Value,
        compression: Option<usize>,
    ) -> Vec<u8> {
        let state_schema = schema.state(state, Direction::Clientbound).unwrap();
        let packet = state_schema.packet_by_name(name).unwrap();
        let body = encode_packet(state_schema, packet, data).unwrap();
        let mut writer = Writer::with_capacity(body.len() + 5);
        writer.varint(packet.id);
        writer.write(&body);
        encode_frame(&writer.into_inner(), compression)
            .unwrap()
            .to_vec()
    }

    async fn read_packet(stream: &mut TcpStream, decoder: &mut FrameDecoder) -> Bytes {
        let mut buffer = [0_u8; 4096];
        loop {
            if let Some(packet) = decoder.next_packet().unwrap() {
                return packet;
            }
            let count = stream.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0, "client closed before expected packet");
            decoder.push(&buffer[..count]).unwrap();
        }
    }

    #[test]
    fn closing_container_is_a_noop_when_no_window_is_open() {
        let inventory = InventoryRuntime::default();
        assert_eq!(active_window_to_close(&inventory).unwrap(), None);
    }

    #[test]
    fn closing_container_returns_the_active_window_when_cursor_is_empty() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Container" }
                }),
            )
            .unwrap();
        assert_eq!(active_window_to_close(&inventory).unwrap(), Some(4));
    }

    #[test]
    fn closing_container_refuses_to_drop_a_carried_cursor_stack() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Container" }
                }),
            )
            .unwrap();
        inventory
            .apply_packet(
                "set_slot",
                &json!({
                    "windowId": -1,
                    "stateId": 0,
                    "slot": -1,
                    "item": { "itemCount": 1, "itemId": 1 }
                }),
            )
            .unwrap();
        assert!(matches!(
            active_window_to_close(&inventory),
            Err(ClientRuntimeError::ContainerCursorNotEmpty)
        ));
    }

    #[test]
    fn move_to_hotbar_accepts_non_empty_source_and_empty_destination() {
        let inventory = inventory_for_move(9, 3, 2, 0);
        assert!(validate_move_inventory_to_hotbar(&inventory, 9, 2).is_ok());
    }

    #[test]
    fn move_to_hotbar_refuses_to_overwrite_occupied_destination() {
        let inventory = inventory_for_move(9, 3, 2, 1);
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, 9, 2),
            Err(ClientRuntimeError::HotbarSlotOccupied(2))
        ));
    }

    #[test]
    fn move_to_hotbar_rejects_missing_or_empty_sources() {
        let inventory = inventory_for_move(9, 0, 2, 0);
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, 9, 2),
            Err(ClientRuntimeError::EmptyMoveSourceSlot(9))
        ));
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, -1, 2),
            Err(ClientRuntimeError::InvalidMoveSourceSlot(-1))
        ));
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, 46, 2),
            Err(ClientRuntimeError::InvalidMoveSourceSlot(46))
        ));
    }

    #[test]
    fn move_to_hotbar_rejects_targeting_the_same_hotbar_slot() {
        let inventory = inventory_for_move(38, 1, 2, 0);
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, 38, 2),
            Err(ClientRuntimeError::SourceAlreadyInHotbar(2))
        ));
    }

    #[test]
    fn move_to_hotbar_uses_the_final_nine_slots_of_open_screen_handler() {
        let mut inventory = InventoryRuntime::default();
        inventory
            .apply_packet(
                "open_window",
                &json!({
                    "windowId": 4,
                    "inventoryType": 5,
                    "windowTitle": { "text": "Container" }
                }),
            )
            .unwrap();
        let mut items = vec![json!({ "itemCount": 0 }); 63];
        items[0] = json!({ "itemCount": 4, "itemId": 1 });
        inventory
            .apply_packet(
                "window_items",
                &json!({
                    "windowId": 4,
                    "stateId": 3,
                    "items": items,
                    "carriedItem": { "itemCount": 0 }
                }),
            )
            .unwrap();

        assert!(validate_move_inventory_to_hotbar(&inventory, 0, 0).is_ok());
    }

    #[test]
    fn move_to_hotbar_rejects_hotbar_indices_outside_vanilla_range() {
        let inventory = inventory_for_move(9, 1, 2, 0);
        assert!(matches!(
            validate_move_inventory_to_hotbar(&inventory, 9, 9),
            Err(ClientRuntimeError::InvalidHotbarSlot(9))
        ));
    }

    fn inbound_play_packet(name: &str, data: Value) -> InboundPacket {
        InboundPacket {
            state: ProtocolState::Play,
            id: 0,
            name: Some(name.to_owned()),
            data: Some(data),
            body: Bytes::new(),
        }
    }

    #[test]
    fn authoritative_vehicle_state_drives_runtime_and_movement_sample() {
        let mut state = ClientState::new();
        state
            .player_mut()
            .apply_join(42, &json!({ "gamemode": "survival" }));
        state
            .entities_mut()
            .apply_packet(
                "spawn_entity",
                &json!({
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
                    "velocity": { "x": 3200, "y": 0, "z": -1600 }
                }),
            )
            .unwrap();

        let passenger_data = json!({ "entityId": 99, "passengers": [42] });
        state
            .apply_inbound(&inbound_play_packet(
                "set_passengers",
                passenger_data.clone(),
            ))
            .unwrap();
        let mut kinematics = PlayerKinematics::default();
        sync_vehicle_kinematics(
            &state,
            &mut kinematics,
            None,
            Some("set_passengers"),
            Some(&passenger_data),
        );
        assert!(kinematics.movement.has_vehicle);
        assert_eq!(kinematics.movement.velocity_x, 0.4);
        assert_eq!(kinematics.movement.velocity_z, -0.2);

        let velocity_data = json!({
            "entityId": 99,
            "velocity": { "x": 8000, "y": 0, "z": 4000 }
        });
        state
            .apply_inbound(&inbound_play_packet(
                "entity_velocity",
                velocity_data.clone(),
            ))
            .unwrap();
        sync_vehicle_kinematics(
            &state,
            &mut kinematics,
            Some(99),
            Some("entity_velocity"),
            Some(&velocity_data),
        );
        assert_eq!(kinematics.movement.velocity_x, 1.0);
        assert_eq!(kinematics.movement.velocity_z, 0.5);

        let mut sample = MovementSample::default();
        sync_movement_sample(&mut sample, &kinematics, true);
        assert!(sample.has_vehicle);
        assert_eq!(sample.velocity_x, 1.0);
        assert_eq!(sample.velocity_z, 0.5);
        let update = MovementTracker::default().update(sample);
        assert_eq!(
            update.movement,
            Some(MovementPacket::PositionLook {
                x: 1.0,
                y: -999.0,
                z: 0.5,
                yaw: sample.yaw,
                pitch: sample.pitch,
                on_ground: sample.on_ground,
            })
        );

        let dismount_data = json!({ "entityId": 99, "passengers": [] });
        state
            .apply_inbound(&inbound_play_packet(
                "set_passengers",
                dismount_data.clone(),
            ))
            .unwrap();
        sync_vehicle_kinematics(
            &state,
            &mut kinematics,
            Some(99),
            Some("set_passengers"),
            Some(&dismount_data),
        );
        assert!(!kinematics.movement.has_vehicle);
        assert_eq!(kinematics.movement.velocity_x, 0.0);
        assert_eq!(kinematics.movement.velocity_z, 0.0);

        let mut walking_sample = MovementSample {
            has_vehicle: true,
            ..MovementSample::default()
        };
        sync_movement_sample(&mut walking_sample, &kinematics, false);
        assert!(!walking_sample.has_vehicle);
    }

    #[tokio::test]
    async fn runtime_applies_and_acknowledges_all_protocol_phase_transitions() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut decoder = FrameDecoder::default();

            let handshake = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&handshake);
            assert_eq!(reader.varint().unwrap(), 0);

            let login_start = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&login_start);
            assert_eq!(reader.varint().unwrap(), 0);

            // Compression and Login Success share one TCP write. The runtime
            // must switch framing on decode and acknowledge before reading on.
            let mut burst = server_frame(
                &schema,
                ProtocolState::Login,
                "compress",
                &json!({ "threshold": 0 }),
                None,
            );
            burst.extend(server_frame(
                &schema,
                ProtocolState::Login,
                "success",
                &json!({
                    "uuid": "00000000-0000-0000-0000-000000000001",
                    "username": "runtime_test",
                    "properties": [],
                    "strictErrorHandling": false
                }),
                Some(0),
            ));
            stream.write_all(&burst).await.unwrap();

            decoder.set_compression(Some(0));
            let login_ack = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&login_ack);
            assert_eq!(reader.varint().unwrap(), 3, "Login Acknowledged");

            stream
                .write_all(&server_frame(
                    &schema,
                    ProtocolState::Configuration,
                    "finish_configuration",
                    &json!({}),
                    Some(0),
                ))
                .await
                .unwrap();
            let configuration_ack = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&configuration_ack);
            assert_eq!(reader.varint().unwrap(), 3, "Finish Configuration");

            stream
                .write_all(&server_frame(
                    &schema,
                    ProtocolState::Play,
                    "start_configuration",
                    &json!({}),
                    Some(0),
                ))
                .await
                .unwrap();
            let reconfiguration_ack = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&reconfiguration_ack);
            assert_eq!(reader.varint().unwrap(), 12, "Configuration Acknowledged");

            // Complete reconfiguration, then send a vanilla absolute position
            // correction. The runtime must reply with Teleport Confirm followed
            // by a full movement acknowledgement before returning to its caller.
            stream
                .write_all(&server_frame(
                    &schema,
                    ProtocolState::Configuration,
                    "finish_configuration",
                    &json!({}),
                    Some(0),
                ))
                .await
                .unwrap();
            let ready_ack = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&ready_ack);
            assert_eq!(reader.varint().unwrap(), 3, "Finish Configuration");

            stream
                .write_all(&server_frame(
                    &schema,
                    ProtocolState::Play,
                    "position",
                    &json!({
                        "x": 12.5,
                        "y": 71.0,
                        "z": -8.25,
                        "yaw": 90.0,
                        "pitch": 15.0,
                        "flags": {
                            "x": false,
                            "y": false,
                            "z": false,
                            "yaw": false,
                            "pitch": false
                        },
                        "teleportId": 42
                    }),
                    Some(0),
                ))
                .await
                .unwrap();

            let teleport_confirm = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&teleport_confirm);
            let teleport_id = reader.varint().unwrap();
            let serverbound = schema
                .state(ProtocolState::Play, Direction::Serverbound)
                .unwrap();
            let teleport_packet = serverbound.packet_by_id(teleport_id).unwrap();
            assert_eq!(teleport_packet.name, "teleport_confirm");
            let teleport_payload =
                decode_packet(serverbound, teleport_packet, reader.rest()).unwrap();
            assert_eq!(teleport_payload["teleportId"], 42);

            let movement_ack = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&movement_ack);
            let movement_id = reader.varint().unwrap();
            let movement_packet = serverbound.packet_by_id(movement_id).unwrap();
            assert_eq!(movement_packet.name, "position_look");
            let movement_payload =
                decode_packet(serverbound, movement_packet, reader.rest()).unwrap();
            assert_eq!(movement_payload["x"], 12.5);
            assert_eq!(movement_payload["y"], 71.0);
            assert_eq!(movement_payload["z"], -8.25);
            assert_eq!(movement_payload["yaw"], 90.0);
            assert_eq!(movement_payload["pitch"], 15.0);
            assert_eq!(movement_payload["onGround"], false);

            // The next local sample must be compared against the corrected
            // position. Vanilla emits action edges before its movement packet.
            for expected_action in ["start_sprinting", "start_sneaking"] {
                let action_frame = read_packet(&mut stream, &mut decoder).await;
                let mut reader = Reader::new(&action_frame);
                let action_id = reader.varint().unwrap();
                let action_packet = serverbound.packet_by_id(action_id).unwrap();
                assert_eq!(action_packet.name, "entity_action");
                let action_payload =
                    decode_packet(serverbound, action_packet, reader.rest()).unwrap();
                assert_eq!(action_payload["entityId"], 42);
                assert_eq!(action_payload["actionId"], expected_action);
            }

            let local_movement = read_packet(&mut stream, &mut decoder).await;
            let mut reader = Reader::new(&local_movement);
            let local_movement_id = reader.varint().unwrap();
            let local_movement_packet = serverbound.packet_by_id(local_movement_id).unwrap();
            assert_eq!(local_movement_packet.name, "position");
            let local_movement_payload =
                decode_packet(serverbound, local_movement_packet, reader.rest()).unwrap();
            assert_eq!(local_movement_payload["x"], 13.0);
            assert_eq!(local_movement_payload["y"], 71.0);
            assert_eq!(local_movement_payload["z"], -8.25);
            assert_eq!(local_movement_payload["onGround"], false);
        });

        let mut runtime = ClientRuntime::connect("127.0.0.1", address.port())
            .await
            .unwrap();
        assert_eq!(runtime.protocol_version(), 767);
        runtime
            .begin_login(
                "127.0.0.1",
                address.port(),
                "runtime_test",
                "00000000-0000-0000-0000-000000000001",
            )
            .await
            .unwrap();

        let compression = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(compression.packet.name.as_deref(), Some("compress"));
        assert_eq!(compression.acknowledged_transition, None);

        let login = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(login.packet.name.as_deref(), Some("success"));
        assert_eq!(
            login.acknowledged_transition,
            Some(SessionAction::EnterConfiguration)
        );
        assert_eq!(runtime.inbound_state(), ProtocolState::Configuration);
        assert_eq!(runtime.outbound_state(), ProtocolState::Configuration);

        let ready = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(ready.packet.name.as_deref(), Some("finish_configuration"));
        assert_eq!(
            ready.acknowledged_transition,
            Some(SessionAction::AcknowledgeConfigurationReady)
        );
        assert_eq!(runtime.inbound_state(), ProtocolState::Play);
        assert_eq!(runtime.outbound_state(), ProtocolState::Play);

        let reconfigure = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(
            reconfigure.packet.name.as_deref(),
            Some("start_configuration")
        );
        assert_eq!(
            reconfigure.acknowledged_transition,
            Some(SessionAction::AcknowledgeReconfiguration)
        );
        assert_eq!(runtime.inbound_state(), ProtocolState::Configuration);
        assert_eq!(runtime.outbound_state(), ProtocolState::Configuration);

        let finish_reconfiguration = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(
            finish_reconfiguration.packet.name.as_deref(),
            Some("finish_configuration")
        );
        assert_eq!(
            finish_reconfiguration.acknowledged_transition,
            Some(SessionAction::AcknowledgeConfigurationReady)
        );

        runtime
            .state_mut()
            .player_mut()
            .apply_join(42, &json!({ "gamemode": "survival" }));
        let corrected = runtime.next_update().await.unwrap().unwrap();
        assert_eq!(corrected.packet.name.as_deref(), Some("position"));
        assert!(corrected.position_correction.is_some());
        let kinematics = runtime.kinematics();
        assert_eq!(kinematics.movement.x, 12.5);
        assert_eq!(kinematics.movement.y, 71.0);
        assert_eq!(kinematics.movement.z, -8.25);
        assert_eq!(kinematics.movement.yaw, 90.0);
        assert_eq!(kinematics.movement.pitch, 15.0);

        let movement = runtime
            .update_movement_with_vertical_velocity(
                MovementSample {
                    x: 13.0,
                    y: 71.0,
                    z: -8.25,
                    yaw: 90.0,
                    pitch: 15.0,
                    on_ground: false,
                    sprinting: true,
                    sneaking: true,
                    ..MovementSample::default()
                },
                -0.0784,
            )
            .await
            .unwrap();
        assert_eq!(runtime.kinematics().velocity_y, -0.0784);
        assert_eq!(
            movement.commands,
            vec![PlayerCommand::StartSprinting, PlayerCommand::StartSneaking]
        );
        assert_eq!(
            movement.movement,
            Some(MovementPacket::Position {
                x: 13.0,
                y: 71.0,
                z: -8.25,
                on_ground: false
            })
        );

        server.await.unwrap();
    }

    #[test]
    fn lectern_button_ids_match_vanilla_screen_handler_contract() {
        assert_eq!(
            super::LecternButton::PreviousPage
                .protocol_button_id()
                .unwrap(),
            1
        );
        assert_eq!(
            super::LecternButton::NextPage.protocol_button_id().unwrap(),
            2
        );
        assert_eq!(
            super::LecternButton::TakeBook.protocol_button_id().unwrap(),
            3
        );
        assert_eq!(
            super::LecternButton::JumpToPage(0)
                .protocol_button_id()
                .unwrap(),
            100
        );
        assert_eq!(
            super::LecternButton::JumpToPage(17)
                .protocol_button_id()
                .unwrap(),
            117
        );
        assert!(
            super::LecternButton::JumpToPage(u32::MAX)
                .protocol_button_id()
                .is_err()
        );
    }

    #[test]
    fn beacon_effect_registry_keys_and_minimum_levels_match_vanilla_tiers() {
        assert_eq!(super::BeaconEffect::Speed.registry_key(), "minecraft:speed");
        assert_eq!(super::BeaconEffect::Haste.registry_key(), "minecraft:haste");
        assert_eq!(
            super::BeaconEffect::Resistance.registry_key(),
            "minecraft:resistance"
        );
        assert_eq!(
            super::BeaconEffect::JumpBoost.registry_key(),
            "minecraft:jump_boost"
        );
        assert_eq!(
            super::BeaconEffect::Strength.registry_key(),
            "minecraft:strength"
        );
        assert_eq!(
            super::BeaconEffect::Regeneration.registry_key(),
            "minecraft:regeneration"
        );
        assert_eq!(super::BeaconEffect::Speed.vanilla_1_21_1_registry_id(), 0);
        assert_eq!(super::BeaconEffect::Haste.vanilla_1_21_1_registry_id(), 2);
        assert_eq!(
            super::BeaconEffect::Strength.vanilla_1_21_1_registry_id(),
            4
        );
        assert_eq!(
            super::BeaconEffect::JumpBoost.vanilla_1_21_1_registry_id(),
            7
        );
        assert_eq!(
            super::BeaconEffect::Regeneration.vanilla_1_21_1_registry_id(),
            9
        );
        assert_eq!(
            super::BeaconEffect::Resistance.vanilla_1_21_1_registry_id(),
            10
        );
        assert_eq!(super::BeaconEffect::Speed.minimum_level(), 1);
        assert_eq!(super::BeaconEffect::Resistance.minimum_level(), 2);
        assert_eq!(super::BeaconEffect::Strength.minimum_level(), 3);
        assert_eq!(super::BeaconEffect::Regeneration.minimum_level(), 4);
        assert!(super::BeaconEffect::Speed.can_be_secondary_of(super::BeaconEffect::Speed, 4));
        assert!(!super::BeaconEffect::Speed.can_be_secondary_of(super::BeaconEffect::Haste, 4));
        assert!(!super::BeaconEffect::Speed.can_be_secondary_of(super::BeaconEffect::Speed, 3));
        assert!(!super::BeaconEffect::Haste.can_be_secondary_of(super::BeaconEffect::Speed, 4));
    }

    #[test]
    fn crafter_slot_state_packet_matches_vanilla_1_21_1_schema() {
        let schema = ProtocolSchema::builtin_1_21_1().expect("load 1.21.1 protocol schema");
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .expect("serverbound Play schema");
        let definition = state
            .packet_by_name("set_slot_state")
            .expect("Set Slot State packet");
        let payload = json!({
            "slot_id": 7,
            "window_id": 42,
            "state": false
        });
        let encoded = encode_packet(state, definition, &payload).unwrap();
        assert_eq!(decode_packet(state, definition, &encoded).unwrap(), payload);
    }

    #[test]
    fn beacon_effect_packet_matches_1_21_1_optional_registry_id_schema() {
        let schema = ProtocolSchema::builtin_1_21_1().expect("load protocol 767 schema");
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .expect("serverbound Play schema");
        let definition = state
            .packet_by_name("set_beacon_effect")
            .expect("Set Beacon Effect packet");
        for payload in [
            json!({ "primary_effect": 0, "secondary_effect": null }),
            json!({ "primary_effect": 0, "secondary_effect": 9 }),
        ] {
            let encoded = encode_packet(state, definition, &payload).unwrap();
            assert_eq!(decode_packet(state, definition, &encoded).unwrap(), payload);
        }
    }
}
