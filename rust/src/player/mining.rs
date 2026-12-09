//! Vanilla 1.21.1 block-breaking speed calculation.
//!
//! The inputs are deliberately explicit. The world model currently knows block
//! state IDs but does not yet provide every block's hardness or every item
//! component rule, so callers must not silently substitute guesses for unknown
//! values. A later adapter can construct this context from synchronized player,
//! inventory, effect, attribute, and block metadata.

use thiserror::Error;

/// Inputs to AbstractBlock::calcBlockBreakingDelta and
/// PlayerEntity::getBlockBreakingSpeed for one block-breaking tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MiningBreakContext {
    /// BlockState.getHardness(world, pos). -1.0 is the unbreakable sentinel.
    pub hardness: f32,
    /// ItemStack.getMiningSpeedMultiplier(block).
    pub tool_speed: f32,
    /// BlockState.isToolRequired().
    pub requires_tool: bool,
    /// ItemStack.isSuitableFor(block), via ToolComponent.correct_for_drops.
    pub correct_tool: bool,
    /// PLAYER_MINING_EFFICIENCY attribute value.
    pub mining_efficiency: f32,
    /// Zero-based Haste amplifier, if active.
    pub haste_amplifier: Option<u8>,
    /// Zero-based Mining Fatigue amplifier, if active.
    pub fatigue_amplifier: Option<u8>,
    /// PLAYER_BLOCK_BREAK_SPEED attribute value.
    pub block_break_speed: f32,
    /// Whether the player is submerged in water.
    pub submerged: bool,
    /// PLAYER_SUBMERGED_MINING_SPEED attribute value.
    pub submerged_mining_speed: f32,
    /// PlayerEntity.isOnGround().
    pub on_ground: bool,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum MiningBreakError {
    #[error("invalid mining input: {0}")]
    InvalidInput(&'static str),
}

impl MiningBreakContext {
    /// Calculate the per-tick block-breaking delta using the vanilla 1.21.1
    /// operation order. Positive infinity is preserved: hardness 0 produces an
    /// infinite delta in vanilla and therefore takes the immediate-break path.
    pub fn calculate_delta(self) -> Result<f32, MiningBreakError> {
        if self.hardness == -1.0 {
            return Ok(0.0);
        }
        if !self.hardness.is_finite() || self.hardness < 0.0 {
            return Err(MiningBreakError::InvalidInput("block hardness"));
        }
        validate_non_negative(self.tool_speed, "tool mining speed")?;
        validate_non_negative(self.block_break_speed, "block break speed attribute")?;

        let mut speed = self.tool_speed;
        if speed > 1.0 {
            validate_non_negative(self.mining_efficiency, "mining efficiency")?;
            speed += self.mining_efficiency;
        }

        if let Some(amplifier) = self.haste_amplifier {
            speed *= 1.0 + (f32::from(amplifier) + 1.0) * 0.2;
        }

        if let Some(amplifier) = self.fatigue_amplifier {
            speed *= match amplifier {
                0 => 0.3,
                1 => 0.09,
                2 => 0.0027,
                _ => 8.1e-4,
            };
        }

        speed *= self.block_break_speed;
        if self.submerged {
            validate_non_negative(
                self.submerged_mining_speed,
                "submerged mining speed attribute",
            )?;
            speed *= self.submerged_mining_speed;
        }
        if !self.on_ground {
            speed /= 5.0;
        }

        let divisor = if !self.requires_tool || self.correct_tool {
            30.0
        } else {
            100.0
        };

        // Preserve IEEE-754 results for hardness == 0: speed > 0 yields +inf,
        // while speed == 0 yields NaN, matching the vanilla float expression.
        Ok(speed / self.hardness / divisor)
    }
}

fn validate_non_negative(value: f32, field: &'static str) -> Result<(), MiningBreakError> {
    if value.is_finite() && value >= 0.0 {
        Ok(())
    } else {
        Err(MiningBreakError::InvalidInput(field))
    }
}

#[cfg(test)]
mod tests {
    use super::{MiningBreakContext, MiningBreakError};

    fn context() -> MiningBreakContext {
        MiningBreakContext {
            hardness: 1.5,
            tool_speed: 1.0,
            requires_tool: true,
            correct_tool: false,
            mining_efficiency: 0.0,
            haste_amplifier: None,
            fatigue_amplifier: None,
            block_break_speed: 1.0,
            submerged: false,
            submerged_mining_speed: 0.2,
            on_ground: true,
        }
    }

    #[test]
    fn hand_mining_uses_non_harvest_divisor() {
        let delta = context().calculate_delta().unwrap();
        assert!((delta - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn correct_tool_uses_harvest_divisor_and_tool_speed() {
        let delta = MiningBreakContext {
            hardness: 1.5,
            tool_speed: 6.0,
            correct_tool: true,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert!((delta - (6.0 / 1.5 / 30.0)).abs() < 1.0e-6);
    }

    #[test]
    fn mining_efficiency_is_added_only_when_base_tool_speed_exceeds_one() {
        let context = MiningBreakContext {
            tool_speed: 1.0,
            mining_efficiency: 100.0,
            ..context()
        };
        assert!((context.calculate_delta().unwrap() - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn unused_conditional_attributes_are_not_read() {
        let context = MiningBreakContext {
            mining_efficiency: f32::NAN,
            submerged_mining_speed: f32::NAN,
            ..context()
        };
        assert!((context.calculate_delta().unwrap() - (1.0 / 150.0)).abs() < 1.0e-7);
    }

    #[test]
    fn haste_fatigue_water_and_airborne_modifiers_follow_vanilla_order() {
        let context = MiningBreakContext {
            tool_speed: 6.0,
            correct_tool: true,
            mining_efficiency: 2.0,
            haste_amplifier: Some(0),
            fatigue_amplifier: Some(0),
            block_break_speed: 1.5,
            submerged: true,
            submerged_mining_speed: 0.2,
            on_ground: false,
            ..context()
        };
        let expected = (8.0 * 1.2 * 0.3 * 1.5 * 0.2 / 5.0) / 1.5 / 30.0;
        assert!((context.calculate_delta().unwrap() - expected).abs() < 1.0e-6);
    }

    #[test]
    fn fatigue_amplifiers_match_vanilla_multipliers() {
        let expected = [0.3, 0.09, 0.0027, 8.1e-4];
        for (amplifier, multiplier) in expected.into_iter().enumerate() {
            let delta = MiningBreakContext {
                fatigue_amplifier: Some(amplifier as u8),
                ..context()
            }
            .calculate_delta()
            .unwrap();
            assert!((delta - (multiplier / 150.0)).abs() < 1.0e-8);
        }
    }

    #[test]
    fn unbreakable_hardness_returns_zero_before_other_inputs_are_used() {
        let context = MiningBreakContext {
            hardness: -1.0,
            tool_speed: f32::NAN,
            ..context()
        };
        assert_eq!(context.calculate_delta().unwrap(), 0.0);
    }

    #[test]
    fn zero_hardness_preserves_positive_infinity_and_zero_over_zero_nan() {
        let instant = MiningBreakContext {
            hardness: 0.0,
            tool_speed: 1.0,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert_eq!(instant, f32::INFINITY);

        let no_speed = MiningBreakContext {
            hardness: 0.0,
            tool_speed: 0.0,
            ..context()
        }
        .calculate_delta()
        .unwrap();
        assert!(no_speed.is_nan());
    }

    #[test]
    fn invalid_non_sentinel_negative_hardness_is_rejected() {
        let context = MiningBreakContext {
            hardness: -2.0,
            ..context()
        };
        assert_eq!(
            context.calculate_delta(),
            Err(MiningBreakError::InvalidInput("block hardness"))
        );
    }
}
