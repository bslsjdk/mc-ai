//! Vanilla 1.21.1 block semantics, compiled from the pinned block catalogue.
//!
//! Two generated tables live here, both derived from the same pinned 1.21.1
//! data the rest of the agent uses:
//!
//! * **ranges** — state-id span, flag mask and hardness in tenths, from
//!   `mcagent/data/pc/1.21.1/blocks.json`;
//! * **shapes** — the collision boxes of every state, from minecraft-data's
//!   `blockCollisionShapes.json`. `dataPaths.json` maps 1.21.1 to the 1.20.5
//!   file because upstream considers the shapes unchanged between those
//!   versions.
//!
//! Shapes matter because one cube per block is not vanilla. A bottom slab is
//! half a block: a player walks onto it, and a planner that calls it a wall
//! refuses routes a real player takes without thinking. A fence is three thin
//! posts, so the gaps between fences are walkable. Doors, trapdoors, carpets,
//! snow layers and hoppers are all *partially* solid, and a pathfinder that
//! models them as cubes is simply wrong about the world.
//!
//! Boxes are stored as `i8` in 1/32-block units. 1/32 rather than 1/16 because
//! bamboo, chains and lily pads sit on a 1/32 grid; `i8` because the tallest
//! vanilla collider is a 1.5-block fence (48 units) and the lowest hangs 0.25
//! below the floor (-8 units), both well inside `i8`. The whole game costs
//! ~81 KiB this way versus ~650 KiB as `f64`.
//!
//! Ranges are sorted by `min_state`, so the flag lookup is a binary search over
//! 1060 entries. The shape lookup is a single index into `state_shapes`.

/// The state occupies volume: it has at least one collision box.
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

/// Sub-block units per block. Vanilla's finest collision grid is 1/32.
pub const UNITS: f64 = 32.0;

/// One collision box of one block state, in 1/32-block units relative to the
/// block's own minimum corner.
///
/// Boxes are allowed to leave the block: a fence is 1.5 tall and a few plants
/// hang below the floor. Callers must not assume `0..=32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeBox {
    pub min_x: i8,
    pub min_y: i8,
    pub min_z: i8,
    pub max_x: i8,
    pub max_y: i8,
    pub max_z: i8,
}

impl ShapeBox {
    /// Lower bound of one axis, in blocks relative to the block corner.
    #[inline]
    pub fn min(self, axis: usize) -> f64 {
        f64::from(match axis {
            0 => self.min_x,
            1 => self.min_y,
            _ => self.min_z,
        }) / UNITS
    }

    /// Upper bound of one axis, in blocks relative to the block corner.
    #[inline]
    pub fn max(self, axis: usize) -> f64 {
        f64::from(match axis {
            0 => self.max_x,
            1 => self.max_y,
            _ => self.max_z,
        }) / UNITS
    }

    /// True when the box is the whole block, which is the common case and has a
    /// cheaper collision test.
    #[inline]
    pub fn is_full_cube(self) -> bool {
        self.min_x == 0
            && self.min_y == 0
            && self.min_z == 0
            && self.max_x == 32
            && self.max_y == 32
            && self.max_z == 32
    }
}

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
    /// All boxes of all shapes, concatenated; `shape_starts` slices them.
    boxes: Vec<ShapeBox>,
    /// `shape_starts[i]..shape_starts[i + 1]` is shape `i`.
    shape_starts: Vec<u32>,
    /// Shape id per state id, indexed directly by state id.
    state_shapes: Vec<u16>,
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

        let shapes = value
            .get("shapes")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "block table is missing shapes".to_owned())?;
        let mut boxes = Vec::new();
        let mut shape_starts = Vec::with_capacity(shapes.len() + 1);
        shape_starts.push(0);
        for shape in shapes {
            let flat = shape
                .as_array()
                .ok_or_else(|| "block table shape must be an array".to_owned())?;
            if flat.len() % 6 != 0 {
                return Err("block table shape is not a multiple of six".to_owned());
            }
            for chunk in flat.chunks(6) {
                let mut values = [0i8; 6];
                for (slot, raw) in values.iter_mut().zip(chunk) {
                    let number = raw
                        .as_i64()
                        .ok_or_else(|| "block table box coordinate is not an integer".to_owned())?;
                    *slot = i8::try_from(number)
                        .map_err(|_| format!("box coordinate {number} exceeds i8"))?;
                }
                boxes.push(ShapeBox {
                    min_x: values[0],
                    min_y: values[1],
                    min_z: values[2],
                    max_x: values[3],
                    max_y: values[4],
                    max_z: values[5],
                });
            }
            shape_starts.push(
                u32::try_from(boxes.len()).map_err(|_| "block table is too large".to_owned())?,
            );
        }

        let state_shapes = value
            .get("stateShapes")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "block table is missing stateShapes".to_owned())?;
        if state_shapes.len() != usize::from(max_state) + 1 {
            return Err(format!(
                "block table has {} state shapes for {} states",
                state_shapes.len(),
                usize::from(max_state) + 1
            ));
        }
        let mut compiled = Vec::with_capacity(state_shapes.len());
        for entry in state_shapes {
            let number = entry
                .as_u64()
                .ok_or_else(|| "block table shape id is not an integer".to_owned())?;
            let shape_id =
                u16::try_from(number).map_err(|_| format!("shape id {number} exceeds u16"))?;
            if usize::from(shape_id) + 1 >= shape_starts.len() {
                return Err(format!("state refers to unknown shape id {shape_id}"));
            }
            compiled.push(shape_id);
        }

        Ok(Self {
            max_state,
            ranges,
            boxes,
            shape_starts,
            state_shapes: compiled,
        })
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

    /// Number of distinct collision shapes.
    #[inline]
    pub fn shape_count(&self) -> usize {
        self.shape_starts.len() - 1
    }

    /// Total collision boxes across every shape, for diagnostics and tests.
    #[inline]
    pub fn box_count(&self) -> usize {
        self.boxes.len()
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

    /// Collision boxes of a state id, in 1/32-block units.
    ///
    /// An unknown id has no boxes, matching [`Self::info`] reporting it as air.
    #[inline]
    pub fn shape(&self, state_id: i32) -> &[ShapeBox] {
        let Ok(state) = u16::try_from(state_id) else {
            return &[];
        };
        let Some(&shape_id) = self.state_shapes.get(usize::from(state)) else {
            return &[];
        };
        let index = usize::from(shape_id);
        let start = self.shape_starts[index] as usize;
        let end = self.shape_starts[index + 1] as usize;
        &self.boxes[start..end]
    }

    /// True when the state has any collision volume at all.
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
