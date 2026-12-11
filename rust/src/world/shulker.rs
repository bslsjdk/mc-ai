//! Deterministic client-side animation state for Vanilla Shulker Box outlines.
//!
//! The block entity receives animation transitions through synced block events,
//! then advances once per client block-entity tick. The outline shape uses the
//! current progress (Vanilla calls getAnimationProgress(1.0F)); interpolation is
//! exposed separately for consumers that need render-time progress.

/// Built-in Minecraft Java 1.21.1 BlockEntityType registry ID for
/// `minecraft:shulker_box`. This registry is client-known and is not part of
/// the server-synchronized dynamic registry set.
pub const VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID: i32 = 23;

/// First block-state ID in the pinned 1.21.1 Shulker block-state range.
pub const VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID: i32 = 12_562;
/// First block ID in the pinned 1.21.1 Shulker block registry range.
pub const VANILLA_1_21_1_FIRST_SHULKER_BLOCK_ID: i32 = 613;
/// One uncolored plus sixteen dyed Shulker block variants.
pub const VANILLA_1_21_1_SHULKER_VARIANT_COUNT: i32 = 17;
/// Each Shulker block variant has six facing states.
pub const VANILLA_1_21_1_SHULKER_FACING_COUNT: i32 = 6;

/// Resolve a pinned 1.21.1 Shulker block-state ID to its concrete block ID.
///
/// States belonging to different facings of one color map to the same block
/// ID. A color change maps to a different block ID, but all 17 Shulker blocks
/// share BlockEntityType.SHULKER_BOX and support the same existing BE instance.
pub const fn vanilla_block_id_from_state_id(state_id: i32) -> Option<i32> {
    let state_count = VANILLA_1_21_1_SHULKER_VARIANT_COUNT * VANILLA_1_21_1_SHULKER_FACING_COUNT;
    if state_id < VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID
        || state_id >= VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID + state_count
    {
        return None;
    }
    let offset = state_id - VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID;
    Some(VANILLA_1_21_1_FIRST_SHULKER_BLOCK_ID + offset / VANILLA_1_21_1_SHULKER_FACING_COUNT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShulkerAnimationStage {
    Closed,
    Opening,
    Opened,
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShulkerAnimation {
    stage: ShulkerAnimationStage,
    viewer_count: u8,
    previous_progress: f32,
    progress: f32,
}

impl Default for ShulkerAnimation {
    fn default() -> Self {
        Self {
            stage: ShulkerAnimationStage::Closed,
            viewer_count: 0,
            previous_progress: 0.0,
            progress: 0.0,
        }
    }
}

impl ShulkerAnimation {
    /// Apply ShulkerBoxBlockEntity.onSyncedBlockEvent(type, data).
    /// Event type 1 updates viewer count; only counts 0 and 1 change the stage.
    pub fn apply_synced_block_event(&mut self, event_type: u8, data: u8) -> bool {
        if event_type != 1 {
            return false;
        }

        self.viewer_count = data;
        match data {
            0 => self.stage = ShulkerAnimationStage::Closing,
            1 => self.stage = ShulkerAnimationStage::Opening,
            _ => {}
        }
        true
    }

    /// Advance exactly one client block-entity tick using Vanilla's 0.1F step.
    pub fn tick(&mut self) {
        self.previous_progress = self.progress;
        match self.stage {
            ShulkerAnimationStage::Closed => self.progress = 0.0,
            ShulkerAnimationStage::Opening => {
                self.progress += 0.1_f32;
                if self.progress >= 1.0 {
                    self.stage = ShulkerAnimationStage::Opened;
                    self.progress = 1.0;
                }
            }
            ShulkerAnimationStage::Opened => self.progress = 1.0,
            ShulkerAnimationStage::Closing => {
                self.progress -= 0.1_f32;
                if self.progress <= 0.0 {
                    self.stage = ShulkerAnimationStage::Closed;
                    self.progress = 0.0;
                }
            }
        }
    }

    pub const fn stage(self) -> ShulkerAnimationStage {
        self.stage
    }

    pub const fn viewer_count(self) -> u8 {
        self.viewer_count
    }

    /// Current progress, matching Vanilla's getAnimationProgress(1.0F).
    pub const fn current_progress(self) -> f32 {
        self.progress
    }

    pub const fn previous_progress(self) -> f32 {
        self.previous_progress
    }

    /// Render-time interpolation. Do not use this for block outline raycasts.
    pub fn interpolated_progress(self, delta: f32) -> f32 {
        self.previous_progress + (self.progress - self.previous_progress) * delta
    }
}

#[cfg(test)]
mod tests {
    use super::{ShulkerAnimation, ShulkerAnimationStage};

    fn close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() <= 1.0e-6,
            "{actual} != {expected}"
        );
    }

    #[test]
    fn all_pinned_shulker_states_map_to_their_concrete_color_block_ids() {
        for variant in 0..super::VANILLA_1_21_1_SHULKER_VARIANT_COUNT {
            for facing in 0..super::VANILLA_1_21_1_SHULKER_FACING_COUNT {
                let state_id = super::VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID
                    + variant * super::VANILLA_1_21_1_SHULKER_FACING_COUNT
                    + facing;
                assert_eq!(
                    super::vanilla_block_id_from_state_id(state_id),
                    Some(super::VANILLA_1_21_1_FIRST_SHULKER_BLOCK_ID + variant),
                    "variant={variant}, facing={facing}, state_id={state_id}"
                );
            }
        }
        assert_eq!(
            super::vanilla_block_id_from_state_id(
                super::VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID - 1
            ),
            None
        );
        assert_eq!(
            super::vanilla_block_id_from_state_id(
                super::VANILLA_1_21_1_FIRST_SHULKER_BLOCK_STATE_ID
                    + super::VANILLA_1_21_1_SHULKER_VARIANT_COUNT
                        * super::VANILLA_1_21_1_SHULKER_FACING_COUNT
            ),
            None
        );
    }

    #[test]
    fn open_and_close_follow_ten_client_ticks_each() {
        let mut animation = ShulkerAnimation::default();
        assert_eq!(animation.stage(), ShulkerAnimationStage::Closed);
        assert!(animation.apply_synced_block_event(1, 1));
        assert_eq!(animation.stage(), ShulkerAnimationStage::Opening);
        for _ in 0..10 {
            animation.tick();
        }
        assert_eq!(animation.stage(), ShulkerAnimationStage::Opened);
        close(animation.current_progress(), 1.0);

        assert!(animation.apply_synced_block_event(1, 0));
        assert_eq!(animation.stage(), ShulkerAnimationStage::Closing);
        for _ in 0..10 {
            animation.tick();
        }
        assert_eq!(animation.stage(), ShulkerAnimationStage::Closed);
        close(animation.current_progress(), 0.0);
    }

    #[test]
    fn additional_viewers_update_count_without_restarting_animation() {
        let mut animation = ShulkerAnimation::default();
        animation.apply_synced_block_event(1, 1);
        for _ in 0..4 {
            animation.tick();
        }
        let progress = animation.current_progress();
        assert!(animation.apply_synced_block_event(1, 2));
        assert_eq!(animation.viewer_count(), 2);
        assert_eq!(animation.stage(), ShulkerAnimationStage::Opening);
        close(animation.current_progress(), progress);
    }

    #[test]
    fn animation_can_reverse_from_its_current_progress() {
        let mut animation = ShulkerAnimation::default();
        animation.apply_synced_block_event(1, 1);
        for _ in 0..4 {
            animation.tick();
        }
        let opening_progress = animation.current_progress();
        animation.apply_synced_block_event(1, 0);
        animation.tick();
        close(animation.current_progress(), opening_progress - 0.1);
        animation.apply_synced_block_event(1, 1);
        animation.tick();
        close(animation.current_progress(), opening_progress);
        assert_eq!(animation.stage(), ShulkerAnimationStage::Opening);
    }

    #[test]
    fn unsupported_event_types_do_not_change_state() {
        let mut animation = ShulkerAnimation::default();
        assert!(!animation.apply_synced_block_event(2, 1));
        assert_eq!(animation.stage(), ShulkerAnimationStage::Closed);
        assert_eq!(animation.viewer_count(), 0);
    }

    #[test]
    fn outline_progress_is_current_not_render_interpolated() {
        let mut animation = ShulkerAnimation::default();
        animation.apply_synced_block_event(1, 1);
        animation.tick();
        close(animation.previous_progress(), 0.0);
        close(animation.current_progress(), 0.1);
        close(animation.interpolated_progress(0.0), 0.0);
        close(animation.interpolated_progress(1.0), 0.1);
        close(animation.interpolated_progress(0.5), 0.05);
    }
}
