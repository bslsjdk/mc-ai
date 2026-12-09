//! Vanilla 1.21.1 block semantics, compiled from the pinned block catalogue.
//!
//! The table is generated from `mcagent/data/pc/1.21.1/blocks.json` (the same
//! file `mcagent-core` embeds) and reduced to what movement actually needs: the
//! state-id range a block occupies, a collision/interaction flag mask, and
//! hardness in tenths. Keeping it a separate generated artifact means this
//! crate never has to parse 750 KiB of JSON at startup.
//!
//! Ranges are sorted by `min_state`, so lookup is a binary search over 1060
//! entries — four to five comparisons per query, no allocation.

/// Occupies its full cube and stops movement.
pub const SOLID: u8 = 1 << 0;
/// Water source or flowing water.
pub const WATER: u8 = 1 << 1;
/// Lava source or flowing lava.
pub const LAVA: u8 = 1 << 2;
/// Damages or traps the player: fire, cactus, powder snow, cobwebs, portals.
pub const HAZARD: u8 = 1 << 3;
/// Can be climbed without a jump.
pub const CLIMB: u8 = 1 << 4;

/// Hardness is stored in tenths; this value means "not breakable".
pub const UNBREAKABLE: i16 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    min_state: u16,
    max_state: u16,
    flags: u8,
    hardness_tenths: i16,
}

/// Decoded semantics for one block state id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockInfo {
    pub flags: u8,
    pub hardness_tenths: i16,
}

impl BlockInfo {
    #[inline]
    pub const fn is_solid(self) -> bool {
        self.flags & SOLID != 0
    }
    #[inline]
    pub const fn is_water(self) -> bool {
        self.flags & WATER != 0
    }
    #[inline]
    pub const fn is_lava(self) -> bool {
        self.flags & LAVA != 0
    }
    #[inline]
    pub const fn is_hazard(self) -> bool {
        self.flags & HAZARD != 0
    }
    #[inline]
    pub const fn is_climbable(self) -> bool {
        self.flags & CLIMB != 0
    }
    #[inline]
    pub const fn is_liquid(self) -> bool {
        self.flags & (WATER | LAVA) != 0
    }
    /// Hardness in seconds, or `None` when the block cannot be broken.
    #[inline]
    pub fn hardness(self) -> Option<f32> {
        if self.hardness_tenths == UNBREAKABLE {
            None
        } else {
            Some(f32::from(self.hardness_tenths) / 10.0)
        }
    }
}

/// The immutable lookup table. Build once, share by reference.
pub struct BlockTable {
    max_state: u16,
    ranges: Vec<Range>,
}

/// The table shipped with the crate: generated from the pinned 1.21.1 catalogue.
const BUILTIN_TABLE: &str = include_str!("../data/block_table.json");

impl BlockTable {
    /// Compile the embedded table. Fails only if the generated artifact is
    /// malformed, which is a build-time mistake rather than a runtime condition.
    pub fn builtin() -> Result<Self, String> {
        Self::from_json(BUILTIN_TABLE)
    }

    /// Compile a table from the same JSON shape as the generated artifact.
    ///
    /// Ranges must be sorted by `min_state` and must not overlap; the loader
    /// enforces both so a bad regeneration cannot silently shadow states.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|error| format!("invalid block table: {error}"))?;
        let max_state = value
            .get("maxState")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "block table is missing maxState".to_owned())?;
        let max_state =
            u16::try_from(max_state).map_err(|_| format!("maxState {max_state} exceeds u16"))?;
        let entries = value
            .get("ranges")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "block table is missing ranges".to_owned())?;

        let mut ranges = Vec::with_capacity(entries.len());
        for entry in entries {
            let fields = entry
                .as_array()
                .ok_or_else(|| "block table range must be an array".to_owned())?;
            let [min, max, flags, hardness] = fields.as_slice() else {
                return Err("block table range must have four elements".to_owned());
            };
            let number = |value: &serde_json::Value, field: &str| -> Result<i64, String> {
                value
                    .as_i64()
                    .ok_or_else(|| format!("block table {field} is not an integer"))
            };
            let min_state = u16::try_from(number(min, "min_state")?)
                .map_err(|_| "min_state exceeds u16".to_owned())?;
            let max_state_of_range = u16::try_from(number(max, "max_state")?)
                .map_err(|_| "max_state exceeds u16".to_owned())?;
            let flags =
                u8::try_from(number(flags, "flags")?).map_err(|_| "flags exceed u8".to_owned())?;
            let hardness_tenths = i16::try_from(number(hardness, "hardness")?)
                .map_err(|_| "hardness exceeds i16".to_owned())?;
            if min_state > max_state_of_range {
                return Err(format!(
                    "block table range {min_state}..={max_state_of_range} is inverted"
                ));
            }
            ranges.push(Range {
                min_state,
                max_state: max_state_of_range,
                flags,
                hardness_tenths,
            });
        }
        for pair in ranges.windows(2) {
            if pair[0].max_state >= pair[1].min_state {
                return Err(format!(
                    "block table ranges overlap: {}..={} then {}..={}",
                    pair[0].min_state, pair[0].max_state, pair[1].min_state, pair[1].max_state
                ));
            }
        }
        Ok(Self { max_state, ranges })
    }

    /// Highest state id the table describes.
    #[inline]
    pub const fn max_state(&self) -> u16 {
        self.max_state
    }

    /// Number of compiled ranges, for diagnostics and tests.
    #[inline]
    pub fn range_count(&self) -> usize {
        self.ranges.len()
    }

    /// Semantics for a state id.
    ///
    /// An id outside the table is reported as air rather than panicking: a
    /// server on a different version would otherwise crash the agent, and air
    /// is the only safe assumption for "this block does not stop you".
    #[inline]
    pub fn info(&self, state_id: i32) -> BlockInfo {
        let Ok(state) = u16::try_from(state_id) else {
            return AIR;
        };
        match self.ranges.binary_search_by(|range| {
            if state < range.min_state {
                std::cmp::Ordering::Greater
            } else if state > range.max_state {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        }) {
            Ok(index) => {
                let range = self.ranges[index];
                BlockInfo {
                    flags: range.flags,
                    hardness_tenths: range.hardness_tenths,
                }
            }
            Err(_) => AIR,
        }
    }

    #[inline]
    pub fn is_solid(&self, state_id: i32) -> bool {
        self.info(state_id).is_solid()
    }

    #[inline]
    pub fn is_liquid(&self, state_id: i32) -> bool {
        self.info(state_id).is_liquid()
    }
}

/// Air: nothing solid, nothing liquid, nothing to break.
pub const AIR: BlockInfo = BlockInfo {
    flags: 0,
    hardness_tenths: 0,
};
