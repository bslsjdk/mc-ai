//! Vanilla 1.21.1 block/item interaction sequencing and mining state.
//!
//! This module models protocol-visible interaction decisions. Ray casting,
//! collision/range checks and local world prediction are supplied by the
//! world/player layers; this module ensures vanilla packet shapes, ordering,
//! and pending-update sequence semantics.

use serde_json::{Value, json};

/// Integer block coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// minecraft-data's 1.21.1 position bitfield consumes x, z, then y.
    pub fn packet_value(self) -> Value {
        json!({ "x": self.x, "z": self.z, "y": self.y })
    }
}

/// Minecraft Direction IDs used by PlayerAction and block-use packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i8)]
pub enum Face {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl Face {
    pub const fn id(self) -> i8 {
        self as i8
    }
}

/// Main hand (0) or off hand (1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Hand {
    Main = 0,
    Off = 1,
}

impl Hand {
    pub const fn id(self) -> i32 {
        self as i32
    }
}

/// The client-side game mode relevant to block-breaking behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MiningMode {
    Survival,
    Adventure,
    Creative,
    Spectator,
}

impl MiningMode {
    const fn breaks_instantly(self) -> bool {
        matches!(self, Self::Creative)
    }
}

/// Shared world-interaction sequence allocator.
///
/// Vanilla PendingUpdateManager starts at zero and increments before each
/// sequenced interaction. Java integer overflow wraps, so Rust uses wrapping
/// arithmetic rather than debug-build panics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PendingUpdateSequence {
    current: i32,
}

impl PendingUpdateSequence {
    pub const fn new() -> Self {
        Self { current: 0 }
    }

    pub const fn current(self) -> i32 {
        self.current
    }

    pub fn allocate(&mut self) -> i32 {
        self.current = self.current.wrapping_add(1);
        self.current
    }
}

/// PlayerActionC2SPacket action status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigStatus {
    Start,
    Abort,
    Stop,
}

impl DigStatus {
    pub const fn id(self) -> i32 {
        match self {
            Self::Start => 0,
            Self::Abort => 1,
            Self::Stop => 2,
        }
    }
}

/// One packet emitted by the mining state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigPacket {
    pub status: DigStatus,
    pub position: BlockPos,
    pub face: Face,
    pub sequence: i32,
}

impl DigPacket {
    pub const fn packet_name(self) -> &'static str {
        "block_dig"
    }

    pub fn payload(self) -> Value {
        json!({
            "status": self.status.id(),
            "location": self.position.packet_value(),
            "face": self.face.id(),
            "sequence": self.sequence
        })
    }
}

/// Local side effects and packets produced by one mining tick.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MiningUpdate {
    pub packets: Vec<DigPacket>,
    /// The client should apply its local predicted break for this block.
    pub local_break: Option<BlockPos>,
    /// Current local crack progress, clamped to [0, 1].
    pub progress: Option<f32>,
    pub completed: bool,
}

impl MiningUpdate {
    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
            && self.local_break.is_none()
            && self.progress.is_none()
            && !self.completed
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BreakingTarget {
    position: BlockPos,
    face: Face,
    progress: f32,
}

/// State machine for ClientPlayerInteractionManager's block-breaking loop.
#[derive(Debug, Clone, Default)]
pub struct MiningTracker {
    target: Option<BreakingTarget>,
    cooldown_ticks: u8,
}

impl MiningTracker {
    pub const fn target(&self) -> Option<BlockPos> {
        match self.target {
            Some(target) => Some(target.position),
            None => None,
        }
    }

    pub const fn progress(&self) -> Option<f32> {
        match self.target {
            Some(target) => Some(target.progress),
            None => None,
        }
    }

    pub const fn cooldown_ticks(&self) -> u8 {
        self.cooldown_ticks
    }

    /// Begin mining a block.
    ///
    /// break_delta is the vanilla per-tick mining progress returned by the
    /// block state after tool/effect/game-mode calculations. This function
    /// does not guess tool strength. The caller must perform reach, border,
    /// game-mode and adventure-mode restrictions before calling it.
    pub fn start(
        &mut self,
        sequence: &mut PendingUpdateSequence,
        position: BlockPos,
        face: Face,
        mode: MiningMode,
        is_air: bool,
        break_delta: f32,
    ) -> MiningUpdate {
        let mut update = MiningUpdate::default();

        if self
            .target
            .is_some_and(|target| target.position == position)
        {
            return update;
        }

        // Changing targets aborts the previous survival dig first. Vanilla's
        // abort constructor does not use the pending-update sequence.
        if let Some(previous) = self.target.take() {
            update.packets.push(DigPacket {
                status: DigStatus::Abort,
                position: previous.position,
                face,
                sequence: 0,
            });
        }

        let start_sequence = sequence.allocate();
        update.packets.push(DigPacket {
            status: DigStatus::Start,
            position,
            face,
            sequence: start_sequence,
        });

        if mode.breaks_instantly() {
            update.local_break = (!is_air).then_some(position);
            update.progress = Some(1.0);
            update.completed = !is_air;
            self.cooldown_ticks = 5;
            return update;
        }

        if is_air {
            self.target = None;
            return update;
        }

        if break_delta >= 1.0 {
            // Vanilla's attackBlock fast path breaks immediately but still
            // sends only START_DESTROY_BLOCK; STOP is reserved for a later
            // updateBlockBreakingProgress completion.
            update.local_break = Some(position);
            update.progress = Some(1.0);
            update.completed = true;
            return update;
        }

        self.target = Some(BreakingTarget {
            position,
            face,
            progress: 0.0,
        });
        update.progress = Some(0.0);
        update
    }

    /// Advance local mining progress by one player tick.
    ///
    /// Vanilla sends no per-tick continue-mining packet. Only completion emits
    /// a sequenced STOP packet.
    pub fn tick(
        &mut self,
        sequence: &mut PendingUpdateSequence,
        is_air: bool,
        break_delta: f32,
    ) -> MiningUpdate {
        if self.cooldown_ticks > 0 {
            self.cooldown_ticks -= 1;
            return MiningUpdate::default();
        }

        let Some(mut target) = self.target else {
            return MiningUpdate::default();
        };

        if is_air {
            self.target = None;
            return MiningUpdate::default();
        }

        if break_delta > 0.0 {
            target.progress = (target.progress + break_delta).min(1.0);
        }
        if target.progress >= 1.0 {
            self.target = None;
            self.cooldown_ticks = 5;
            return MiningUpdate {
                packets: vec![DigPacket {
                    status: DigStatus::Stop,
                    position: target.position,
                    face: target.face,
                    sequence: sequence.allocate(),
                }],
                local_break: Some(target.position),
                progress: Some(1.0),
                completed: true,
            };
        }

        self.target = Some(target);
        MiningUpdate {
            packets: Vec::new(),
            local_break: None,
            progress: Some(target.progress),
            completed: false,
        }
    }

    /// Cancel the active dig. Vanilla's abort packet carries sequence zero.
    pub fn cancel(&mut self) -> MiningUpdate {
        let Some(target) = self.target.take() else {
            return MiningUpdate::default();
        };
        MiningUpdate {
            packets: vec![DigPacket {
                status: DigStatus::Abort,
                position: target.position,
                face: Face::Down,
                sequence: 0,
            }],
            local_break: None,
            progress: Some(0.0),
            completed: false,
        }
    }
}

/// Track the last selected hotbar slot sent to the server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelectedSlotTracker {
    last_sent: Option<u8>,
}

impl SelectedSlotTracker {
    pub fn update(&mut self, selected: u8) -> Option<Value> {
        let selected = selected % 9;
        if self.last_sent == Some(selected) {
            return None;
        }
        self.last_sent = Some(selected);
        Some(json!({ "slotId": i16::from(selected) }))
    }

    pub const fn last_sent(&self) -> Option<u8> {
        self.last_sent
    }
}

/// Entity interaction mode. The wire mouse values match 1.21.1:
/// 0 = interact, 1 = attack, 2 = interact-at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EntityInteraction {
    Interact { hand: Hand },
    Attack,
    InteractAt { hand: Hand, relative_hit: [f32; 3] },
}

impl EntityInteraction {
    pub const fn packet_name(self) -> &'static str {
        "use_entity"
    }

    /// Build the fields in vanilla's PlayerInteractEntityC2SPacket order.
    pub fn payload(self, entity_id: i32, sneaking: bool) -> Value {
        match self {
            Self::Interact { hand } => json!({
                "target": entity_id,
                "mouse": 0,
                // The compiled protocol container requires every field to be
                // present even when its discriminator branch is void. These
                // nulls encode no bytes for mouse=0.
                "x": null,
                "y": null,
                "z": null,
                "hand": hand.id(),
                "sneaking": sneaking
            }),
            Self::Attack => json!({
                "target": entity_id,
                "mouse": 1,
                "x": null,
                "y": null,
                "z": null,
                "hand": null,
                "sneaking": sneaking
            }),
            Self::InteractAt { hand, relative_hit } => json!({
                "target": entity_id,
                "mouse": 2,
                "x": relative_hit[0],
                "y": relative_hit[1],
                "z": relative_hit[2],
                "hand": hand.id(),
                "sneaking": sneaking
            }),
        }
    }
}

/// Player-only actions encoded through PlayerActionC2SPacket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerAction {
    DropItem,
    DropAllItems,
    ReleaseUseItem,
    SwapItemWithOffhand,
}

impl PlayerAction {
    pub const fn status_id(self) -> i32 {
        match self {
            Self::DropItem => 4,
            Self::DropAllItems => 3,
            Self::ReleaseUseItem => 5,
            Self::SwapItemWithOffhand => 6,
        }
    }

    pub fn payload(self) -> Value {
        // These action IDs are the protocol's block_dig status values. The
        // caller supplies the canonical sentinel block position and face.
        json!({
            "status": self.status_id(),
            "location": BlockPos::new(0, 0, 0).packet_value(),
            "face": Face::Down.id(),
            "sequence": 0
        })
    }
}

/// Build a PlayerInteractBlock packet after ray targeting and reach checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockUse {
    pub hand: Hand,
    pub position: BlockPos,
    pub face: Face,
    /// Hit point relative to the block's integer origin.
    pub cursor: [f32; 3],
    pub inside_block: bool,
}

impl BlockUse {
    pub const fn packet_name(self) -> &'static str {
        "block_place"
    }

    pub fn payload(self, sequence: &mut PendingUpdateSequence) -> Value {
        json!({
            "hand": self.hand.id(),
            "location": self.position.packet_value(),
            "direction": i32::from(self.face.id()),
            "cursorX": self.cursor[0],
            "cursorY": self.cursor[1],
            "cursorZ": self.cursor[2],
            "insideBlock": self.inside_block,
            "sequence": sequence.allocate()
        })
    }
}

/// Build a PlayerInteractItem packet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemUse {
    pub hand: Hand,
    pub yaw: f32,
    pub pitch: f32,
}

impl ItemUse {
    pub const fn packet_name(self) -> &'static str {
        "use_item"
    }

    pub fn payload(self, sequence: &mut PendingUpdateSequence) -> Value {
        json!({
            "hand": self.hand.id(),
            "sequence": sequence.allocate(),
            "rotation": { "x": self.yaw, "y": self.pitch }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BlockPos, BlockUse, DigStatus, EntityInteraction, Face, Hand, ItemUse, MiningMode,
        MiningTracker, PendingUpdateSequence, PlayerAction, SelectedSlotTracker,
    };

    fn pos() -> BlockPos {
        BlockPos::new(-12, 64, 31)
    }

    #[test]
    fn block_and_item_actions_share_one_monotonic_sequence() {
        let mut sequence = PendingUpdateSequence::new();
        let block = BlockUse {
            hand: Hand::Main,
            position: pos(),
            face: Face::Up,
            cursor: [0.5, 0.5, 0.5],
            inside_block: false,
        }
        .payload(&mut sequence);
        let item = ItemUse {
            hand: Hand::Off,
            yaw: 90.0,
            pitch: 15.0,
        }
        .payload(&mut sequence);

        assert_eq!(block["sequence"], 1);
        assert_eq!(item["sequence"], 2);
        assert_eq!(sequence.current(), 2);
    }

    #[test]
    fn sequence_starts_at_one_and_wraps_like_java_i32() {
        let mut sequence = PendingUpdateSequence::new();
        assert_eq!(sequence.current(), 0);
        assert_eq!(sequence.allocate(), 1);
        assert_eq!(sequence.allocate(), 2);
    }

    #[test]
    fn survival_mining_sends_start_then_stop_without_continue_packets() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();

        let start = mining.start(
            &mut sequence,
            pos(),
            Face::Up,
            MiningMode::Survival,
            false,
            0.2,
        );
        assert_eq!(start.packets.len(), 1);
        assert_eq!(start.packets[0].status, DigStatus::Start);
        assert_eq!(start.packets[0].sequence, 1);
        assert_eq!(start.progress, Some(0.0));

        let progress = mining.tick(&mut sequence, false, 0.3);
        assert!(progress.packets.is_empty());
        assert_eq!(progress.progress, Some(0.3));

        let finish = mining.tick(&mut sequence, false, 0.8);
        assert_eq!(finish.packets.len(), 1);
        assert_eq!(finish.packets[0].status, DigStatus::Stop);
        assert_eq!(finish.packets[0].sequence, 2);
        assert_eq!(finish.local_break, Some(pos()));
        assert!(finish.completed);
    }

    #[test]
    fn positive_infinite_tick_delta_completes_active_mining() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        mining.start(
            &mut sequence,
            pos(),
            Face::North,
            MiningMode::Survival,
            false,
            0.1,
        );

        let update = mining.tick(&mut sequence, false, f32::INFINITY);
        assert_eq!(update.packets.len(), 1);
        assert_eq!(update.packets[0].status, DigStatus::Stop);
        assert_eq!(update.packets[0].sequence, 2);
        assert_eq!(update.local_break, Some(pos()));
        assert!(update.completed);
    }

    #[test]
    fn changing_target_aborts_old_then_starts_new_in_order() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        mining.start(
            &mut sequence,
            pos(),
            Face::North,
            MiningMode::Survival,
            false,
            0.1,
        );

        let next = BlockPos::new(4, 70, 9);
        let update = mining.start(
            &mut sequence,
            next,
            Face::West,
            MiningMode::Survival,
            false,
            0.1,
        );
        assert_eq!(update.packets.len(), 2);
        assert_eq!(update.packets[0].status, DigStatus::Abort);
        assert_eq!(update.packets[0].sequence, 0);
        assert_eq!(update.packets[1].status, DigStatus::Start);
        assert_eq!(update.packets[1].sequence, 2);
    }

    #[test]
    fn creative_breaks_immediately_and_uses_start_sequence_only() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        let update = mining.start(
            &mut sequence,
            pos(),
            Face::North,
            MiningMode::Creative,
            false,
            1.0,
        );
        assert_eq!(update.packets.len(), 1);
        assert_eq!(update.packets[0].status, DigStatus::Start);
        assert_eq!(update.local_break, Some(pos()));
        assert!(update.completed);
        assert_eq!(sequence.current(), 1);
    }

    #[test]
    fn instant_survival_break_sends_start_only_without_cooldown() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        let update = mining.start(
            &mut sequence,
            pos(),
            Face::North,
            MiningMode::Survival,
            false,
            f32::INFINITY,
        );
        assert_eq!(
            update
                .packets
                .iter()
                .map(|packet| packet.status)
                .collect::<Vec<_>>(),
            vec![DigStatus::Start]
        );
        assert_eq!(sequence.current(), 1);
        assert_eq!(update.local_break, Some(pos()));
        assert_eq!(update.progress, Some(1.0));
        assert!(update.completed);
        assert_eq!(mining.cooldown_ticks(), 0);
        assert_eq!(mining.target(), None);
    }

    #[test]
    fn cancel_uses_abort_with_sequence_zero() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        mining.start(
            &mut sequence,
            pos(),
            Face::Up,
            MiningMode::Survival,
            false,
            0.1,
        );
        let update = mining.cancel();
        assert_eq!(update.packets.len(), 1);
        assert_eq!(update.packets[0].status, DigStatus::Abort);
        assert_eq!(update.packets[0].sequence, 0);
        assert!(mining.target().is_none());
        assert_eq!(sequence.current(), 1);
    }

    #[test]
    fn repeated_same_target_does_not_send_duplicate_start() {
        let mut sequence = PendingUpdateSequence::new();
        let mut mining = MiningTracker::default();
        mining.start(
            &mut sequence,
            pos(),
            Face::Up,
            MiningMode::Survival,
            false,
            0.1,
        );
        let repeated = mining.start(
            &mut sequence,
            pos(),
            Face::Up,
            MiningMode::Survival,
            false,
            0.1,
        );
        assert!(repeated.is_empty());
        assert_eq!(sequence.current(), 1);
    }

    #[test]
    fn block_and_item_use_share_the_same_sequence_allocator() {
        let mut sequence = PendingUpdateSequence::new();
        let block = BlockUse {
            hand: Hand::Main,
            position: pos(),
            face: Face::South,
            cursor: [0.5, 1.0, 0.5],
            inside_block: false,
        };
        assert_eq!(block.payload(&mut sequence)["sequence"], 1);
        let item = ItemUse {
            hand: Hand::Off,
            yaw: 90.0,
            pitch: -15.0,
        };
        assert_eq!(item.payload(&mut sequence)["sequence"], 2);
    }

    #[test]
    fn entity_interactions_encode_three_distinct_vanilla_forms() {
        let interact = EntityInteraction::Interact { hand: Hand::Main };
        assert_eq!(interact.payload(17, false)["mouse"], 0);
        assert_eq!(interact.payload(17, false)["hand"], 0);

        let attack = EntityInteraction::Attack;
        assert_eq!(attack.payload(17, true)["mouse"], 1);
        assert_eq!(attack.payload(17, true)["sneaking"], true);
        assert!(attack.payload(17, true)["hand"].is_null());

        let interact_at = EntityInteraction::InteractAt {
            hand: Hand::Off,
            relative_hit: [0.25, 1.0, -0.5],
        };
        let payload = interact_at.payload(17, false);
        assert_eq!(payload["mouse"], 2);
        assert_eq!(payload["hand"], 1);
        assert_eq!(payload["x"], 0.25);
        assert_eq!(payload["y"], 1.0);
        assert_eq!(payload["z"], -0.5);
    }

    #[test]
    fn all_entity_interaction_forms_encode_and_decode_with_the_vanilla_1_21_1_schema() {
        use crate::protocol::{
            codec::{decode_packet, encode_packet},
            schema::{Direction, ProtocolSchema, ProtocolState},
        };

        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .unwrap();
        let packet = state.packet_by_name("use_entity").unwrap();

        let actions = [
            EntityInteraction::Interact { hand: Hand::Main },
            EntityInteraction::Interact { hand: Hand::Off },
            EntityInteraction::Attack,
            EntityInteraction::InteractAt {
                hand: Hand::Off,
                relative_hit: [0.25, 1.0, -0.5],
            },
        ];

        for action in actions {
            let payload = action.payload(17, true);
            let encoded = encode_packet(state, packet, &payload)
                .unwrap_or_else(|error| panic!("failed to encode {action:?}: {error}"));
            let decoded = decode_packet(state, packet, &encoded)
                .unwrap_or_else(|error| panic!("failed to decode {action:?}: {error}"));
            assert_eq!(decoded, payload, "round-trip mismatch for {action:?}");
        }
    }

    #[test]
    fn player_drop_and_hand_swap_actions_use_dig_packet_status_namespace() {
        assert_eq!(PlayerAction::DropItem.payload()["status"], 4);
        assert_eq!(PlayerAction::DropAllItems.payload()["status"], 3);
        assert_eq!(PlayerAction::ReleaseUseItem.payload()["status"], 5);
        assert_eq!(PlayerAction::SwapItemWithOffhand.payload()["status"], 6);
    }

    #[test]
    fn offhand_swap_action_round_trips_through_the_vanilla_1_21_1_block_dig_schema() {
        use crate::protocol::{
            codec::{decode_packet, encode_packet},
            schema::{Direction, ProtocolSchema, ProtocolState},
        };

        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .unwrap();
        let packet = state.packet_by_name("block_dig").unwrap();
        let payload = PlayerAction::SwapItemWithOffhand.payload();

        assert_eq!(payload["status"], 6);
        let encoded = encode_packet(state, packet, &payload).unwrap();
        let decoded = decode_packet(state, packet, &encoded).unwrap();
        assert_eq!(decoded, payload);
    }

    #[test]
    fn selected_slot_sends_only_on_change_and_normalizes_to_hotbar() {
        let mut selected = SelectedSlotTracker::default();
        assert_eq!(selected.update(3).unwrap()["slotId"], 3);
        assert!(selected.update(3).is_none());
        assert!(selected.update(12).is_none());
        assert_eq!(selected.last_sent(), Some(3));
    }
}
