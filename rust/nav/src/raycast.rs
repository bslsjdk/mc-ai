//! Vanilla 1.21.1 block-outline ray casting.
//!
//! This is deliberately separate from blocks::ShapeBox: that table contains
//! collision geometry quantized to 1/32-block units, while vanilla outline
//! shapes contain coordinates such as thirds and position-dependent offsets.
//! The generated outline asset therefore stores f64 coordinates.
//!
//! The runtime is strict. It returns an explicit error rather than guessing
//! when an outline depends on a block entity, interaction shape, or unloaded
//! block. Position offsets and bounded out-of-cell geometry are modelled
//! explicitly. Fluids are not considered (FluidHandling.NONE).

use std::collections::{HashMap, HashSet};

use crate::world::BlockView;

const BUILTIN_OUTLINES: &str = include_str!("../data/block_outline_table.json");
const TIE_EPSILON: f64 = 1.0e-10;
const INTERSECTION_EPSILON: f64 = 1.0e-9;
const DEFAULT_MAX_STEPS: usize = 1024;

/// One axis-aligned box in a block state's vanilla outline shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlineBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// The face through which a ray enters (or leaves, when it starts inside) an outline box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RayFace {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

/// Why a state cannot yet be ray-cast with the static outline table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedOutline {
    WorldDependent,
    /// Retained for compatibility; 1.21.1 raycast corrections are modelled separately.
    InteractionShape,
    PositionalOffset,
    OutOfCell,
}

/// Failure while loading the generated table or tracing through the world.
#[derive(Debug, Clone, PartialEq)]
pub enum RaycastError {
    InvalidTable(String),
    InvalidRay,
    DegenerateRay,
    CoordinateOutOfRange,
    TooManySteps {
        limit: usize,
    },
    UnloadedBlock {
        x: i32,
        y: i32,
        z: i32,
    },
    UnknownState {
        state_id: i32,
    },
    UnsupportedState {
        state_id: i32,
        reason: UnsupportedOutline,
    },
}

impl std::fmt::Display for RaycastError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidTable(reason) => write!(formatter, "invalid outline table: {reason}"),
            Self::InvalidRay => formatter.write_str("ray coordinates must be finite"),
            Self::DegenerateRay => formatter.write_str("ray start and end must differ"),
            Self::CoordinateOutOfRange => {
                formatter.write_str("ray coordinates exceed the supported block range")
            }
            Self::TooManySteps { limit } => {
                write!(formatter, "ray exceeded the {limit}-cell traversal limit")
            }
            Self::UnloadedBlock { x, y, z } => {
                write!(formatter, "ray entered unloaded block ({x}, {y}, {z})")
            }
            Self::UnknownState { state_id } => {
                write!(
                    formatter,
                    "block state {state_id} is not in the pinned 1.21.1 table"
                )
            }
            Self::UnsupportedState { state_id, reason } => {
                write!(
                    formatter,
                    "block state {state_id} needs unsupported outline context: {reason:?}"
                )
            }
        }
    }
}

impl std::error::Error for RaycastError {}

/// One successful block-outline intersection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RaycastHit {
    pub block: (i32, i32, i32),
    pub state_id: i32,
    pub point: [f64; 3],
    pub face: RayFace,
    /// Distance from the ray start to the hit point, in blocks.
    pub distance: f64,
    /// True when the ray started inside the selected outline box.
    pub inside_block: bool,
}

/// Runtime context needed by the outline variants extracted from vanilla.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RaycastOptions {
    /// Main-hand item ID. Only relevant to blocks with a held-item outline.
    pub main_hand_item_id: Option<u16>,
    /// Off-hand item ID. Vanilla's held-item shape context checks both hands.
    pub off_hand_item_id: Option<u16>,
    /// Maximum number of visited cells, including super-cover corner neighbours.
    pub max_steps: usize,
}

#[derive(Debug, Clone, Copy)]
struct RaySegment {
    start: [f64; 3],
    delta: [f64; 3],
    distance: f64,
    main_hand_item_id: Option<u16>,
    off_hand_item_id: Option<u16>,
}

#[derive(Debug, Clone, Copy)]
struct OutlineHitContext {
    segment: RaySegment,
    origin: [i32; 3],
    state_id: i32,
    offset: [f64; 3],
    interval_start: f64,
    interval_end: f64,
}

impl RaycastOptions {
    pub fn with_main_hand_item(mut self, item_id: u16) -> Self {
        self.main_hand_item_id = Some(item_id);
        self
    }

    pub fn with_off_hand_item(mut self, item_id: u16) -> Self {
        self.off_hand_item_id = Some(item_id);
        self
    }

    fn step_limit(self) -> usize {
        if self.max_steps == 0 {
            DEFAULT_MAX_STEPS
        } else {
            self.max_steps
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct OffsetParameters {
    max_horizontal: f32,
    vertical_multiplier: f32,
}

/// Parsed outline geometry for all Vanilla 1.21.1 block states.
pub struct OutlineTable {
    max_state: u16,
    state_shapes: Vec<u16>,
    shapes: Vec<Vec<OutlineBox>>,
    /// state id -> (required held item id, alternate shape id)
    held_shapes: HashMap<u16, (u16, u16)>,
    /// Vanilla getRaycastShape overrides, used only to correct the hit face.
    raycast_shapes: HashMap<u16, u16>,
    world_dependent: HashSet<u16>,
    /// State-specific limits used by Vanilla's position-seeded outline offset.
    position_offsets: HashMap<u16, OffsetParameters>,
    out_of_cell: HashSet<u16>,
    /// Maximum outline extension below the owning cell, including position offsets.
    out_of_cell_below: [f64; 3],
    /// Maximum outline extension above the owning cell, including position offsets.
    out_of_cell_above: [f64; 3],
}

impl OutlineTable {
    /// Parse the checked-in outline asset. The table is compiled once and then
    /// shared immutably by all ray queries.
    pub fn builtin() -> Result<Self, RaycastError> {
        Self::from_json(BUILTIN_OUTLINES)
    }

    /// Parse a generated outline JSON document.
    ///
    /// All state IDs and shape references are checked before the table becomes
    /// usable. Invalid generated data is a startup error, never a silent miss.
    pub fn from_json(json: &str) -> Result<Self, RaycastError> {
        let value: serde_json::Value = serde_json::from_str(json)
            .map_err(|error| RaycastError::InvalidTable(error.to_string()))?;

        let read_u64 = |object: &serde_json::Value, key: &str| -> Result<u64, RaycastError> {
            object
                .get(key)
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| RaycastError::InvalidTable(format!("missing or invalid {key}")))
        };

        let format_version = read_u64(&value, "formatVersion")?;
        if format_version != 1 {
            return Err(RaycastError::InvalidTable(format!(
                "unsupported formatVersion {format_version}"
            )));
        }
        if value
            .get("minecraftVersion")
            .and_then(serde_json::Value::as_str)
            != Some("1.21.1")
        {
            return Err(RaycastError::InvalidTable(
                "asset is not pinned to Minecraft 1.21.1".to_owned(),
            ));
        }

        let max_state = u16::try_from(read_u64(&value, "maxState")?)
            .map_err(|_| RaycastError::InvalidTable("maxState exceeds u16".to_owned()))?;
        let raw_shapes = value
            .get("shapes")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RaycastError::InvalidTable("missing shapes array".to_owned()))?;
        let mut shapes = Vec::with_capacity(raw_shapes.len());
        for (shape_index, raw_shape) in raw_shapes.iter().enumerate() {
            let boxes = raw_shape.as_array().ok_or_else(|| {
                RaycastError::InvalidTable(format!("shape {shape_index} is not an array"))
            })?;
            let mut compiled = Vec::with_capacity(boxes.len());
            for (box_index, raw_box) in boxes.iter().enumerate() {
                let coordinates = raw_box.as_array().ok_or_else(|| {
                    RaycastError::InvalidTable(format!(
                        "shape {shape_index} box {box_index} is not an array"
                    ))
                })?;
                if coordinates.len() != 6 {
                    return Err(RaycastError::InvalidTable(format!(
                        "shape {shape_index} box {box_index} must have six coordinates"
                    )));
                }
                let mut values = [0.0; 6];
                for (slot, raw) in values.iter_mut().zip(coordinates) {
                    *slot = raw.as_f64().ok_or_else(|| {
                        RaycastError::InvalidTable(format!(
                            "shape {shape_index} box {box_index} has a non-number coordinate"
                        ))
                    })?;
                    if !slot.is_finite() {
                        return Err(RaycastError::InvalidTable(format!(
                            "shape {shape_index} box {box_index} has a non-finite coordinate"
                        )));
                    }
                }
                let min = [values[0], values[1], values[2]];
                let max = [values[3], values[4], values[5]];
                if (0..3).any(|axis| min[axis] >= max[axis]) {
                    return Err(RaycastError::InvalidTable(format!(
                        "shape {shape_index} box {box_index} is inverted or empty"
                    )));
                }
                compiled.push(OutlineBox { min, max });
            }
            shapes.push(compiled);
        }
        if shapes.is_empty() {
            return Err(RaycastError::InvalidTable(
                "outline table has no shapes".to_owned(),
            ));
        }

        let raw_state_shapes = value
            .get("stateShapes")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RaycastError::InvalidTable("missing stateShapes array".to_owned()))?;
        if raw_state_shapes.len() != usize::from(max_state) + 1 {
            return Err(RaycastError::InvalidTable(format!(
                "stateShapes has {} entries; expected {}",
                raw_state_shapes.len(),
                usize::from(max_state) + 1
            )));
        }
        let mut state_shapes = Vec::with_capacity(raw_state_shapes.len());
        for (state_id, raw_shape_id) in raw_state_shapes.iter().enumerate() {
            let shape_id = raw_shape_id.as_u64().ok_or_else(|| {
                RaycastError::InvalidTable(format!("state {state_id} has an invalid shape id"))
            })?;
            let shape_id = usize::try_from(shape_id).map_err(|_| {
                RaycastError::InvalidTable(format!("state {state_id} shape id exceeds usize"))
            })?;
            if shape_id >= shapes.len() {
                return Err(RaycastError::InvalidTable(format!(
                    "state {state_id} references missing shape {shape_id}"
                )));
            }
            state_shapes.push(u16::try_from(shape_id).map_err(|_| {
                RaycastError::InvalidTable(format!("state {state_id} shape id exceeds u16"))
            })?);
        }

        let read_state_set = |category: &str| -> Result<HashSet<u16>, RaycastError> {
            let raw = value
                .get("unsupportedStates")
                .and_then(|entry| entry.get(category))
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| {
                    RaycastError::InvalidTable(format!(
                        "missing unsupportedStates.{category} array"
                    ))
                })?;
            let mut states = HashSet::with_capacity(raw.len());
            for entry in raw {
                let id = entry.as_u64().ok_or_else(|| {
                    RaycastError::InvalidTable(format!(
                        "unsupportedStates.{category} contains a non-integer"
                    ))
                })?;
                let id = u16::try_from(id).map_err(|_| {
                    RaycastError::InvalidTable(format!(
                        "unsupportedStates.{category} state exceeds u16"
                    ))
                })?;
                if id > max_state || !states.insert(id) {
                    return Err(RaycastError::InvalidTable(format!(
                        "unsupportedStates.{category} has an invalid or duplicate state {id}"
                    )));
                }
            }
            Ok(states)
        };

        let declared_offsets = read_state_set("positionalOffset")?;
        let raw_offsets = value
            .get("offsets")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RaycastError::InvalidTable("missing offsets array".to_owned()))?;
        let mut position_offsets = HashMap::with_capacity(raw_offsets.len());
        for entry in raw_offsets {
            let fields = entry.as_array().ok_or_else(|| {
                RaycastError::InvalidTable("offset entry is not an array".to_owned())
            })?;
            if fields.len() != 3 {
                return Err(RaycastError::InvalidTable(
                    "offset entry must have three fields".to_owned(),
                ));
            }
            let raw_state = fields[0].as_u64().ok_or_else(|| {
                RaycastError::InvalidTable("offset state id is invalid".to_owned())
            })?;
            let state = u16::try_from(raw_state)
                .map_err(|_| RaycastError::InvalidTable("offset state exceeds u16".to_owned()))?;
            let raw_horizontal = fields[1].as_f64().ok_or_else(|| {
                RaycastError::InvalidTable("horizontal offset limit is invalid".to_owned())
            })?;
            let raw_vertical = fields[2].as_f64().ok_or_else(|| {
                RaycastError::InvalidTable("vertical offset multiplier is invalid".to_owned())
            })?;
            let max_horizontal = raw_horizontal as f32;
            let vertical_multiplier = raw_vertical as f32;
            if state > max_state
                || !raw_horizontal.is_finite()
                || !raw_vertical.is_finite()
                || !max_horizontal.is_finite()
                || !vertical_multiplier.is_finite()
                || max_horizontal < 0.0
                || vertical_multiplier < 0.0
                || position_offsets
                    .insert(
                        state,
                        OffsetParameters {
                            max_horizontal,
                            vertical_multiplier,
                        },
                    )
                    .is_some()
            {
                return Err(RaycastError::InvalidTable(format!(
                    "offset entry for state {state} is invalid or duplicated"
                )));
            }
        }
        if position_offsets.keys().copied().collect::<HashSet<_>>() != declared_offsets {
            return Err(RaycastError::InvalidTable(
                "offset table does not match unsupportedStates.positionalOffset".to_owned(),
            ));
        }

        let mut held_shapes = HashMap::new();
        let raw_held = value
            .get("held")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RaycastError::InvalidTable("missing held array".to_owned()))?;
        for entry in raw_held {
            let fields = entry.as_array().ok_or_else(|| {
                RaycastError::InvalidTable("held entry is not an array".to_owned())
            })?;
            if fields.len() != 4 {
                return Err(RaycastError::InvalidTable(
                    "held entry must have four fields".to_owned(),
                ));
            }
            let state = fields[0]
                .as_u64()
                .ok_or_else(|| RaycastError::InvalidTable("held state id is invalid".to_owned()))?;
            let item = fields[1]
                .as_u64()
                .ok_or_else(|| RaycastError::InvalidTable("held item id is invalid".to_owned()))?;
            let shape = fields[3]
                .as_u64()
                .ok_or_else(|| RaycastError::InvalidTable("held shape id is invalid".to_owned()))?;
            let state = u16::try_from(state)
                .map_err(|_| RaycastError::InvalidTable("held state exceeds u16".to_owned()))?;
            let item = u16::try_from(item)
                .map_err(|_| RaycastError::InvalidTable("held item exceeds u16".to_owned()))?;
            let shape = u16::try_from(shape)
                .map_err(|_| RaycastError::InvalidTable("held shape exceeds u16".to_owned()))?;
            if state > max_state || usize::from(shape) >= shapes.len() {
                return Err(RaycastError::InvalidTable(
                    "held entry refers to an unknown state or shape".to_owned(),
                ));
            }
            if held_shapes.insert(state, (item, shape)).is_some() {
                return Err(RaycastError::InvalidTable(format!(
                    "state {state} has multiple held-item outline overrides"
                )));
            }
        }

        let raw_raycast_shapes = value
            .get("raycastShapes")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| RaycastError::InvalidTable("missing raycastShapes array".to_owned()))?;
        let mut raycast_shapes = HashMap::with_capacity(raw_raycast_shapes.len());
        for entry in raw_raycast_shapes {
            let fields = entry.as_array().ok_or_else(|| {
                RaycastError::InvalidTable("raycast shape entry is not an array".to_owned())
            })?;
            if fields.len() != 2 {
                return Err(RaycastError::InvalidTable(
                    "raycast shape entry must have two fields".to_owned(),
                ));
            }
            let state = fields[0].as_u64().ok_or_else(|| {
                RaycastError::InvalidTable("raycast shape state id is invalid".to_owned())
            })?;
            let shape = fields[1].as_u64().ok_or_else(|| {
                RaycastError::InvalidTable("raycast shape reference is invalid".to_owned())
            })?;
            let state = u16::try_from(state).map_err(|_| {
                RaycastError::InvalidTable("raycast shape state exceeds u16".to_owned())
            })?;
            let shape = u16::try_from(shape).map_err(|_| {
                RaycastError::InvalidTable("raycast shape id exceeds u16".to_owned())
            })?;
            if state > max_state
                || usize::from(shape) >= shapes.len()
                || shapes[usize::from(shape)].is_empty()
                || raycast_shapes.insert(state, shape).is_some()
            {
                return Err(RaycastError::InvalidTable(format!(
                    "raycast shape entry for state {state} is invalid or duplicated"
                )));
            }
        }

        let raw_held_states = value
            .get("heldContextStates")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| {
                RaycastError::InvalidTable("missing heldContextStates array".to_owned())
            })?;
        let declared_held: HashSet<u16> = raw_held_states
            .iter()
            .map(|entry| {
                let id = entry.as_u64().ok_or_else(|| {
                    RaycastError::InvalidTable("heldContextStates has a non-integer".to_owned())
                })?;
                u16::try_from(id).map_err(|_| {
                    RaycastError::InvalidTable("heldContextStates state exceeds u16".to_owned())
                })
            })
            .collect::<Result<_, _>>()?;
        if declared_held.len() != raw_held_states.len()
            || declared_held != held_shapes.keys().copied().collect()
        {
            return Err(RaycastError::InvalidTable(
                "heldContextStates does not match held overrides".to_owned(),
            ));
        }

        let world_dependent = read_state_set("worldDependent")?;
        let out_of_cell = read_state_set("outOfCell")?;
        let (out_of_cell_below, out_of_cell_above) = calculate_out_of_cell_margins(
            &out_of_cell,
            &state_shapes,
            &shapes,
            &held_shapes,
            &position_offsets,
        )?;

        Ok(Self {
            max_state,
            state_shapes,
            shapes,
            held_shapes,
            raycast_shapes,
            world_dependent,
            position_offsets,
            out_of_cell,
            out_of_cell_below,
            out_of_cell_above,
        })
    }

    pub const fn max_state(&self) -> u16 {
        self.max_state
    }

    pub fn shape_count(&self) -> usize {
        self.shapes.len()
    }

    pub fn state_count(&self) -> usize {
        self.state_shapes.len()
    }

    /// Outline boxes for one state under the supplied held-item context.
    ///
    /// The function returns an error for state classes where the static asset
    /// is insufficient to reproduce vanilla's live outline.
    pub fn outline(
        &self,
        state_id: i32,
        main_hand_item_id: Option<u16>,
        off_hand_item_id: Option<u16>,
    ) -> Result<&[OutlineBox], RaycastError> {
        let state = self.validate_state_id(state_id)?;
        self.validate_static_outline_context(state_id, state, false)?;
        Ok(self.selected_shape(state, main_hand_item_id, off_hand_item_id))
    }

    fn validate_state_id(&self, state_id: i32) -> Result<u16, RaycastError> {
        u16::try_from(state_id)
            .ok()
            .filter(|state| *state <= self.max_state)
            .ok_or(RaycastError::UnknownState { state_id })
    }

    fn validate_static_outline_context(
        &self,
        state_id: i32,
        state: u16,
        has_block_position: bool,
    ) -> Result<(), RaycastError> {
        let reason = if self.world_dependent.contains(&state) {
            Some(UnsupportedOutline::WorldDependent)
        } else if !has_block_position && self.position_offsets.contains_key(&state) {
            Some(UnsupportedOutline::PositionalOffset)
        } else if self.out_of_cell.contains(&state) {
            Some(UnsupportedOutline::OutOfCell)
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err(RaycastError::UnsupportedState { state_id, reason });
        }
        Ok(())
    }

    fn validate_positioned_outline_context(
        &self,
        state_id: i32,
        state: u16,
    ) -> Result<(), RaycastError> {
        let reason = if self.world_dependent.contains(&state) && !is_shulker_state_id(state_id) {
            Some(UnsupportedOutline::WorldDependent)
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err(RaycastError::UnsupportedState { state_id, reason });
        }
        Ok(())
    }

    fn selected_shape(
        &self,
        state: u16,
        main_hand_item_id: Option<u16>,
        off_hand_item_id: Option<u16>,
    ) -> &[OutlineBox] {
        let held_item_matches = self
            .held_shapes
            .get(&state)
            .is_some_and(|(required_item, _)| {
                main_hand_item_id == Some(*required_item)
                    || off_hand_item_id == Some(*required_item)
            });
        let shape = if held_item_matches {
            self.held_shapes[&state].1
        } else {
            self.state_shapes[usize::from(state)]
        };
        &self.shapes[usize::from(shape)]
    }

    fn outline_at(
        &self,
        state_id: i32,
        position: [i32; 3],
        main_hand_item_id: Option<u16>,
        off_hand_item_id: Option<u16>,
    ) -> Result<(&[OutlineBox], [f64; 3]), RaycastError> {
        let state = self.validate_state_id(state_id)?;
        self.validate_positioned_outline_context(state_id, state)?;
        let shape = self.selected_shape(state, main_hand_item_id, off_hand_item_id);
        let offset = self
            .position_offsets
            .get(&state)
            .map_or([0.0; 3], |parameters| {
                vanilla_outline_offset(position, *parameters)
            });
        Ok((shape, offset))
    }

    /// Trace a finite segment through loaded blocks using a super-cover DDA.
    ///
    /// Returns the first outline hit, Ok(None) for a completely loaded miss,
    /// and an error if any traversed cell lacks enough information to establish
    /// the vanilla outline result.
    pub fn raycast<V: BlockView + ?Sized>(
        &self,
        view: &V,
        start: [f64; 3],
        end: [f64; 3],
        options: RaycastOptions,
    ) -> Result<Option<RaycastHit>, RaycastError> {
        if !start
            .iter()
            .chain(end.iter())
            .all(|value| value.is_finite())
        {
            return Err(RaycastError::InvalidRay);
        }
        let delta = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
        let distance = delta[0].hypot(delta[1]).hypot(delta[2]);
        if !distance.is_finite() {
            return Err(RaycastError::InvalidRay);
        }
        if distance <= f64::EPSILON {
            return Err(RaycastError::DegenerateRay);
        }
        let segment = RaySegment {
            start,
            delta,
            distance,
            main_hand_item_id: options.main_hand_item_id,
            off_hand_item_id: options.off_hand_item_id,
        };

        let mut cell = [0_i32; 3];
        for axis in 0..3 {
            for coordinate in [start[axis], end[axis]] {
                let floored = coordinate.floor();
                if floored < f64::from(i32::MIN) || floored > f64::from(i32::MAX) {
                    return Err(RaycastError::CoordinateOutOfRange);
                }
            }
            cell[axis] = start[axis].floor() as i32;
        }

        let mut step = [0_i32; 3];
        let mut t_delta = [f64::INFINITY; 3];
        let mut t_max = [f64::INFINITY; 3];
        for axis in 0..3 {
            if delta[axis] > 0.0 {
                step[axis] = 1;
                t_delta[axis] = 1.0 / delta[axis];
                t_max[axis] = (f64::from(cell[axis]) + 1.0 - start[axis]) / delta[axis];
            } else if delta[axis] < 0.0 {
                step[axis] = -1;
                t_delta[axis] = -1.0 / delta[axis];
                t_max[axis] = (start[axis] - f64::from(cell[axis])) / -delta[axis];
            }
        }

        let mut t_enter = 0.0;
        let mut visited = 0_usize;
        let limit = options.step_limit();

        loop {
            visited += 1;
            if visited > limit {
                return Err(RaycastError::TooManySteps { limit });
            }
            let t_exit = t_max[0].min(t_max[1]).min(t_max[2]).min(1.0);
            if let Some(hit) = self.hit_in_cell(view, cell, segment, t_enter, t_exit)? {
                return Ok(Some(hit));
            }
            let at_endpoint = t_exit >= 1.0 - TIE_EPSILON;
            let mut tied_axes = [0_usize; 3];
            let mut tied_count = 0_usize;
            for (axis, next_boundary) in t_max.iter().enumerate() {
                if (*next_boundary - t_exit).abs() <= TIE_EPSILON {
                    tied_axes[tied_count] = axis;
                    tied_count += 1;
                }
            }

            if tied_count == 0 {
                return if at_endpoint {
                    Ok(None)
                } else {
                    Err(RaycastError::InvalidRay)
                };
            }

            // At an edge/corner crossing, visit every side-adjacent cell at the
            // crossing point before entering the diagonal cell. At the endpoint,
            // include the diagonal cell because there is no next loop pass.
            // The fixed-size axis buffer avoids a heap allocation per DDA step.
            let full_mask = (1_usize << tied_count) - 1;
            let mask_end = if at_endpoint {
                full_mask + 1
            } else {
                full_mask
            };
            for mask in 1..mask_end {
                let mut neighbour = cell;
                for (bit, axis) in tied_axes.iter().take(tied_count).enumerate() {
                    if mask & (1 << bit) != 0 {
                        neighbour[*axis] = neighbour[*axis]
                            .checked_add(step[*axis])
                            .ok_or(RaycastError::CoordinateOutOfRange)?;
                    }
                }
                visited += 1;
                if visited > limit {
                    return Err(RaycastError::TooManySteps { limit });
                }
                if let Some(hit) = self.hit_in_cell(view, neighbour, segment, t_exit, t_exit)? {
                    return Ok(Some(hit));
                }
            }

            if at_endpoint {
                return Ok(None);
            }

            for axis in tied_axes.iter().take(tied_count) {
                cell[*axis] = cell[*axis]
                    .checked_add(step[*axis])
                    .ok_or(RaycastError::CoordinateOutOfRange)?;
                t_max[*axis] += t_delta[*axis];
            }
            t_enter = t_exit;
        }
    }

    fn hit_in_cell<V: BlockView + ?Sized>(
        &self,
        view: &V,
        cell: [i32; 3],
        segment: RaySegment,
        interval_start: f64,
        interval_end: f64,
    ) -> Result<Option<RaycastHit>, RaycastError> {
        // Position offsets can make a shape protrude along multiple axes.
        // The generated asset proves every extension is less than one block,
        // so the owner is within the 3x3x3 neighbourhood of this DDA cell.
        const AXIS_OFFSETS: [i32; 3] = [0, -1, 1];

        let mut best: Option<(f64, RaycastHit)> = None;
        for dx in AXIS_OFFSETS {
            for dy in AXIS_OFFSETS {
                for dz in AXIS_OFFSETS {
                    let candidate_offset = [dx, dy, dz];
                    let mut origin = [0_i32; 3];
                    let mut coordinate_valid = true;
                    for axis in 0..3 {
                        let Some(value) = cell[axis].checked_add(candidate_offset[axis]) else {
                            coordinate_valid = false;
                            break;
                        };
                        origin[axis] = value;
                    }
                    if !coordinate_valid {
                        continue;
                    }

                    // Restrict the broad phase to the candidate's protruding slab
                    // inside the current DDA cell. Exact per-state AABBs and positional
                    // offsets remain the narrow phase.
                    let mut search_bounds = OutlineBox {
                        min: [0.0; 3],
                        max: [1.0; 3],
                    };
                    let mut candidate_relevant = true;
                    for axis in 0..3 {
                        match candidate_offset[axis] {
                            -1 => {
                                let shulker_margin =
                                    if candidate_offset.iter().filter(|v| **v != 0).count() == 1 {
                                        SHULKER_MAX_EXTENSION
                                    } else {
                                        0.0
                                    };
                                let margin = self.out_of_cell_above[axis].max(shulker_margin);
                                if margin <= OUT_OF_CELL_EPSILON {
                                    candidate_relevant = false;
                                    break;
                                }
                                // The candidate is one cell below/behind. Only
                                // its protruding slab can intersect this DDA cell.
                                search_bounds.min[axis] = 1.0;
                                search_bounds.max[axis] = 1.0 + margin;
                            }
                            1 => {
                                let shulker_margin =
                                    if candidate_offset.iter().filter(|v| **v != 0).count() == 1 {
                                        SHULKER_MAX_EXTENSION
                                    } else {
                                        0.0
                                    };
                                let margin = self.out_of_cell_below[axis].max(shulker_margin);
                                if margin <= OUT_OF_CELL_EPSILON {
                                    candidate_relevant = false;
                                    break;
                                }
                                // The candidate is one cell above/ahead. Its
                                // protruding slab lies immediately before zero.
                                search_bounds.min[axis] = -margin;
                                search_bounds.max[axis] = 0.0;
                            }
                            _ => {}
                        }
                    }
                    if !candidate_relevant {
                        continue;
                    }
                    let search_end = best.map_or(interval_end, |(best_t, _)| best_t);
                    if !ray_interval_intersects_box(
                        segment.start,
                        segment.delta,
                        origin,
                        search_bounds,
                        interval_start,
                        search_end,
                    ) {
                        continue;
                    }

                    let state_id = view.block_state(origin[0], origin[1], origin[2]).ok_or(
                        RaycastError::UnloadedBlock {
                            x: origin[0],
                            y: origin[1],
                            z: origin[2],
                        },
                    )?;
                    let state = self.validate_state_id(state_id)?;
                    let is_shulker = is_shulker_state_id(state_id);
                    if candidate_offset != [0, 0, 0]
                        && !self.out_of_cell.contains(&state)
                        && !is_shulker
                    {
                        continue;
                    }

                    let (boxes, offset) = self.outline_at(
                        state_id,
                        origin,
                        segment.main_hand_item_id,
                        segment.off_hand_item_id,
                    )?;
                    let raycast_boxes = self
                        .raycast_shapes
                        .get(&state)
                        .map(|shape| self.shapes[usize::from(*shape)].as_slice());
                    if is_shulker {
                        let progress = view
                            .shulker_animation_progress(origin[0], origin[1], origin[2])
                            .unwrap_or(0.0);
                        if !progress.is_finite() || !(0.0..=1.0).contains(&progress) {
                            return Err(RaycastError::UnsupportedState {
                                state_id,
                                reason: UnsupportedOutline::WorldDependent,
                            });
                        }
                        let outline = shulker_outline_box(state_id, progress);
                        consider_outline_hit(
                            &mut best,
                            &outline,
                            OutlineHitContext {
                                segment,
                                origin,
                                state_id,
                                offset: [0.0; 3],
                                interval_start,
                                interval_end,
                            },
                            None,
                        );
                    } else {
                        for outline in boxes {
                            consider_outline_hit(
                                &mut best,
                                outline,
                                OutlineHitContext {
                                    segment,
                                    origin,
                                    state_id,
                                    offset,
                                    interval_start,
                                    interval_end,
                                },
                                raycast_boxes,
                            );
                        }
                    }
                }
            }
        }

        Ok(best.map(|(_, hit)| hit))
    }
}

const fn is_shulker_state_id(state_id: i32) -> bool {
    state_id >= 12562 && state_id <= 12663
}

/// Convert a Shulker state into its dynamic outline AABB.
///
/// Pinned 1.21.1 state order is north, east, south, west, up, down.
/// Vanilla uses 0.5F * currentAnimationProgress (delta=1.0F), not the
/// render-interpolated progress, when constructing getOutlineShape().
fn shulker_outline_box(state_id: i32, progress: f32) -> OutlineBox {
    let facing = (state_id - 12562).rem_euclid(6);
    let extension = f64::from(0.5_f32 * progress);
    let mut outline = OutlineBox {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    match facing {
        0 => outline.min[2] -= extension, // north (-Z)
        1 => outline.max[0] += extension, // east (+X)
        2 => outline.max[2] += extension, // south (+Z)
        3 => outline.min[0] -= extension, // west (-X)
        4 => outline.max[1] += extension, // up (+Y)
        5 => outline.min[1] -= extension, // down (-Y)
        _ => unreachable!("facing is reduced modulo six"),
    }
    outline
}

fn consider_outline_hit(
    best: &mut Option<(f64, RaycastHit)>,
    outline: &OutlineBox,
    context: OutlineHitContext,
    raycast_shape: Option<&[OutlineBox]>,
) {
    let segment = context.segment;
    let Some((t, face, inside_block)) = intersect_outline(
        segment.start,
        segment.delta,
        context.origin,
        *outline,
        context.offset,
    ) else {
        return;
    };
    if t + INTERSECTION_EPSILON < context.interval_start
        || t - INTERSECTION_EPSILON > context.interval_end
        || best.is_some_and(|(best_t, _)| t >= best_t - INTERSECTION_EPSILON)
    {
        return;
    }
    // Vanilla BlockView.raycastBlock keeps the OUTLINE hit position, but replaces
    // its face when getRaycastShape intersects the same ray at a strictly nearer point.
    let face = raycast_shape
        .and_then(|boxes| {
            boxes
                .iter()
                .filter_map(|raycast_box| {
                    intersect_outline(
                        segment.start,
                        segment.delta,
                        context.origin,
                        *raycast_box,
                        [0.0; 3],
                    )
                    .map(|(raycast_t, raycast_face, _)| (raycast_t, raycast_face))
                })
                .min_by(|left, right| left.0.total_cmp(&right.0))
        })
        .filter(|(raycast_t, _)| *raycast_t < t)
        .map_or(face, |(_, raycast_face)| raycast_face);
    let hit = RaycastHit {
        block: (context.origin[0], context.origin[1], context.origin[2]),
        state_id: context.state_id,
        point: [
            segment.start[0] + segment.delta[0] * t,
            segment.start[1] + segment.delta[1] * t,
            segment.start[2] + segment.delta[2] * t,
        ],
        face,
        distance: segment.distance * t.clamp(0.0, 1.0),
        inside_block,
    };
    *best = Some((t, hit));
}

/// Reproduces the position hash used by Vanilla 1.21.1's block model/outline
/// offsetter. The first multiply is intentionally 32-bit (Java int semantics);
/// all later arithmetic wraps at 64 bits (Java long semantics).
fn vanilla_block_position_hash(x: i32, z: i32) -> i64 {
    let mut seed = i64::from(x.wrapping_mul(3_129_871)) ^ i64::from(z).wrapping_mul(116_129_781);
    seed = seed
        .wrapping_mul(seed)
        .wrapping_mul(42_317_861)
        .wrapping_add(seed.wrapping_mul(11));
    seed >> 16
}

/// Calculate the exact XZ/XYZ offsets from the Vanilla 1.21.1 block settings.
fn vanilla_outline_offset(position: [i32; 3], parameters: OffsetParameters) -> [f64; 3] {
    let hash = vanilla_block_position_hash(position[0], position[2]);
    let horizontal = |bits: u32| {
        let fraction = bits as f32 / 15.0_f32;
        ((f64::from(fraction) - 0.5) * 0.5).clamp(
            -f64::from(parameters.max_horizontal),
            f64::from(parameters.max_horizontal),
        )
    };
    let x = horizontal((hash & 0x0f) as u32);
    let z = horizontal(((hash >> 8) & 0x0f) as u32);
    let vertical_fraction = ((hash >> 4) & 0x0f) as u32 as f32 / 15.0_f32;
    let y = (f64::from(vertical_fraction) - 1.0) * f64::from(parameters.vertical_multiplier);
    [x, y, z]
}

const OUT_OF_CELL_EPSILON: f64 = 1.0e-12;
const SHULKER_MAX_EXTENSION: f64 = 0.5;

/// Calculate a conservative per-axis extension bound for every state marked
/// out-of-cell. Position-seeded XZ/XYZ offsets are included in the bound.
/// The DDA searches the 3x3x3 neighbourhood, so a state extending by a full
/// block or more is rejected at table load.
fn calculate_out_of_cell_margins(
    out_of_cell: &HashSet<u16>,
    state_shapes: &[u16],
    shapes: &[Vec<OutlineBox>],
    held_shapes: &HashMap<u16, (u16, u16)>,
    position_offsets: &HashMap<u16, OffsetParameters>,
) -> Result<([f64; 3], [f64; 3]), RaycastError> {
    let mut global_below = [0.0_f64; 3];
    let mut global_above = [0.0_f64; 3];

    for state in out_of_cell {
        let default_shape = *state_shapes.get(usize::from(*state)).ok_or_else(|| {
            RaycastError::InvalidTable(format!("out-of-cell state {state} has no shape"))
        })?;
        let mut shape_ids = vec![default_shape];
        if let Some((_, held_shape)) = held_shapes.get(state) {
            shape_ids.push(*held_shape);
        }

        let parameters = position_offsets
            .get(state)
            .copied()
            .unwrap_or(OffsetParameters {
                max_horizontal: 0.0,
                vertical_multiplier: 0.0,
            });
        let mut state_below = [0.0_f64; 3];
        let mut state_above = [0.0_f64; 3];
        for shape_id in shape_ids {
            let shape = shapes.get(usize::from(shape_id)).ok_or_else(|| {
                RaycastError::InvalidTable(format!(
                    "out-of-cell state {state} references missing shape {shape_id}"
                ))
            })?;
            for outline in shape {
                for axis in 0..3 {
                    let min_offset = if axis == 1 {
                        -f64::from(parameters.vertical_multiplier)
                    } else {
                        -f64::from(parameters.max_horizontal)
                    };
                    let max_offset = if axis == 1 {
                        0.0
                    } else {
                        f64::from(parameters.max_horizontal)
                    };
                    state_below[axis] =
                        state_below[axis].max((-(outline.min[axis] + min_offset)).max(0.0));
                    state_above[axis] =
                        state_above[axis].max((outline.max[axis] + max_offset - 1.0).max(0.0));
                }
            }
        }

        if state_below
            .iter()
            .chain(state_above.iter())
            .any(|margin| *margin >= 1.0)
        {
            return Err(RaycastError::InvalidTable(format!(
                "out-of-cell state {state} exceeds the bounded neighbour model"
            )));
        }

        for axis in 0..3 {
            global_below[axis] = global_below[axis].max(state_below[axis]);
            global_above[axis] = global_above[axis].max(state_above[axis]);
        }
    }

    Ok((global_below, global_above))
}

/// Whether the finite ray intersects an AABB during the supplied DDA interval.
/// Unlike intersect_outline, this broad-phase helper only tests interval overlap
/// and therefore also handles a ray that begins inside the expanded box.
fn ray_interval_intersects_box(
    start: [f64; 3],
    delta: [f64; 3],
    cell: [i32; 3],
    bounds: OutlineBox,
    interval_start: f64,
    interval_end: f64,
) -> bool {
    let mut near = interval_start;
    let mut far = interval_end;
    for axis in 0..3 {
        let min = f64::from(cell[axis]) + bounds.min[axis];
        let max = f64::from(cell[axis]) + bounds.max[axis];
        if delta[axis].abs() <= f64::EPSILON {
            if start[axis] < min - INTERSECTION_EPSILON || start[axis] > max + INTERSECTION_EPSILON
            {
                return false;
            }
            continue;
        }

        let first = (min - start[axis]) / delta[axis];
        let second = (max - start[axis]) / delta[axis];
        near = near.max(first.min(second));
        far = far.min(first.max(second));
        if near > far + INTERSECTION_EPSILON {
            return false;
        }
    }
    near <= far + INTERSECTION_EPSILON
}

fn intersect_outline(
    start: [f64; 3],
    delta: [f64; 3],
    cell: [i32; 3],
    outline: OutlineBox,
    offset: [f64; 3],
) -> Option<(f64, RayFace, bool)> {
    let mut near = f64::NEG_INFINITY;
    let mut far = f64::INFINITY;
    let mut near_face = None;
    let mut far_face = None;
    let mut inside = true;

    for axis in 0..3 {
        let min = f64::from(cell[axis]) + outline.min[axis] + offset[axis];
        let max = f64::from(cell[axis]) + outline.max[axis] + offset[axis];
        if start[axis] < min - INTERSECTION_EPSILON || start[axis] > max + INTERSECTION_EPSILON {
            inside = false;
        }

        if delta[axis].abs() <= f64::EPSILON {
            if start[axis] < min || start[axis] > max {
                return None;
            }
            continue;
        }

        let (axis_near, axis_far, entry_face, exit_face) = if delta[axis] > 0.0 {
            (
                (min - start[axis]) / delta[axis],
                (max - start[axis]) / delta[axis],
                min_face(axis),
                max_face(axis),
            )
        } else {
            (
                (max - start[axis]) / delta[axis],
                (min - start[axis]) / delta[axis],
                max_face(axis),
                min_face(axis),
            )
        };

        if axis_near > near {
            near = axis_near;
            near_face = Some(entry_face);
        }
        if axis_far < far {
            far = axis_far;
            far_face = Some(exit_face);
        }
        if near > far + INTERSECTION_EPSILON {
            return None;
        }
    }

    let (t, face, started_inside) = if inside || near < 0.0 {
        (far, far_face?, true)
    } else {
        (near, near_face?, false)
    };
    if !t.is_finite() || t < -INTERSECTION_EPSILON || t > 1.0 + INTERSECTION_EPSILON {
        return None;
    }
    Some((t.clamp(0.0, 1.0), face, started_inside))
}

const fn min_face(axis: usize) -> RayFace {
    match axis {
        0 => RayFace::West,
        1 => RayFace::Down,
        _ => RayFace::North,
    }
}

const fn max_face(axis: usize) -> RayFace {
    match axis {
        0 => RayFace::East,
        1 => RayFace::Up,
        _ => RayFace::South,
    }
}

#[cfg(test)]
mod tests {
    use crate::world::GridWorld;

    use super::{
        OutlineBox, OutlineTable, RayFace, RaycastError, RaycastOptions, UnsupportedOutline,
    };

    #[test]
    fn builtin_outline_asset_covers_every_pinned_state() {
        let table = OutlineTable::builtin().unwrap();
        assert_eq!(table.max_state(), 26_683);
        assert_eq!(table.state_count(), 26_684);
        assert_eq!(table.shape_count(), 712);
        assert_eq!(
            table.outline(1, None, None).unwrap().len(),
            1,
            "stone is a full cube"
        );
    }

    #[test]
    fn ray_hits_full_cube_outline_and_returns_vanilla_face() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(0, 0, 0, 1);

        let hit = table
            .raycast(
                &world,
                [0.5, 0.5, -1.0],
                [0.5, 0.5, 2.0],
                RaycastOptions::default(),
            )
            .unwrap()
            .unwrap();

        assert_eq!(hit.block, (0, 0, 0));
        assert_eq!(hit.state_id, 1);
        assert_eq!(hit.face, RayFace::North);
        assert!((hit.point[2] - 0.0).abs() < 1.0e-9);
        assert!((hit.distance - 1.0).abs() < 1.0e-9);
        assert!(!hit.inside_block);
    }

    #[test]
    fn ray_miss_requires_loaded_cells_and_never_treats_unknown_as_air() {
        let table = OutlineTable::builtin().unwrap();
        let world = GridWorld::new(-64, 384);
        let miss = table
            .raycast(
                &world,
                [0.5, 0.5, 0.5],
                [0.5, 0.5, 3.5],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(miss.is_none());

        let mut unloaded = GridWorld::new(-64, 384);
        unloaded.mark_unloaded(0, 0, 1);
        assert_eq!(
            table.raycast(
                &unloaded,
                [0.5, 0.5, 0.5],
                [0.5, 0.5, 3.5],
                RaycastOptions::default(),
            ),
            Err(RaycastError::UnloadedBlock { x: 0, y: 0, z: 1 })
        );
    }

    #[test]
    fn outlines_preserve_non_cube_and_thin_vanilla_geometry() {
        let table = OutlineTable::builtin().unwrap();
        let mut slab_world = GridWorld::new(-64, 384);
        slab_world.set(0, 0, 0, 11_165); // oak_slab, bottom half

        let lower_hit = table
            .raycast(
                &slab_world,
                [0.5, 0.25, -1.0],
                [0.5, 0.25, 2.0],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(lower_hit.is_some());

        let upper_miss = table
            .raycast(
                &slab_world,
                [0.5, 0.75, -1.0],
                [0.5, 0.75, 2.0],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(upper_miss.is_none());

        let mut pane_world = GridWorld::new(-64, 384);
        pane_world.set(0, 0, 0, 6_810); // connected glass_pane
        let through_gap = table
            .raycast(
                &pane_world,
                [0.1, 0.5, -1.0],
                [0.1, 0.5, 2.0],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(
            through_gap.is_none(),
            "a full-cube approximation would be wrong here"
        );
    }

    #[test]
    fn endpoint_on_voxel_boundary_includes_the_adjacent_block() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(0, 0, 0, 1);
        let hit = table
            .raycast(
                &world,
                [0.5, 0.5, -1.0],
                [0.5, 0.5, 0.0],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(hit.is_some());
        assert!((hit.unwrap().distance - 1.0).abs() < 1.0e-9);
    }

    #[test]
    fn endpoint_on_positive_x_boundary_includes_adjacent_block() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(1, 0, 0, 1);
        let hit = table
            .raycast(
                &world,
                [0.5, 0.5, 0.5],
                [1.0, 0.5, 0.5],
                RaycastOptions::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(hit.block, (1, 0, 0));
        assert_eq!(hit.face, RayFace::West);
        assert!((hit.distance - 0.5).abs() < 1.0e-9);
    }

    #[test]
    fn ray_rejects_endpoints_outside_the_supported_coordinate_range() {
        let table = OutlineTable::builtin().unwrap();
        let world = GridWorld::new(-64, 384);
        assert_eq!(
            table.raycast(
                &world,
                [0.5, 0.5, 0.5],
                [f64::from(i32::MAX) + 1.0, 0.5, 0.5],
                RaycastOptions::default(),
            ),
            Err(RaycastError::CoordinateOutOfRange)
        );
    }

    #[test]
    fn world_dependent_outlines_fail_closed_and_static_ray_shapes_are_available() {
        let table = OutlineTable::builtin().unwrap();
        assert!(matches!(
            table.outline(12_562, None, None),
            Err(RaycastError::UnsupportedState {
                reason: UnsupportedOutline::WorldDependent,
                ..
            })
        ));

        assert_eq!(table.raycast_shapes.len(), 59);
        assert!(table.outline(7_398, None, None).is_ok());
        let cauldron_id = table.raycast_shapes[&7_398];
        assert_eq!(
            table.shapes[usize::from(cauldron_id)].as_slice(),
            &[OutlineBox {
                min: [0.125, 0.25, 0.125],
                max: [0.875, 1.0, 0.875],
            }]
        );
        let hopper_north = table.shapes[usize::from(table.raycast_shapes[&9_226])].as_slice();
        assert!(hopper_north.contains(&OutlineBox {
            min: [0.375, 0.5, 0.0],
            max: [0.625, 0.625, 0.25],
        }));
        assert_eq!(
            table.shapes[usize::from(table.raycast_shapes[&19_372])],
            table.shapes[1],
            "the composter's raycast correction shape is a full cube"
        );
    }

    #[test]
    fn raycast_correction_table_covers_exact_pinned_state_ranges() {
        let table = OutlineTable::builtin().unwrap();
        let mut expected = (7_398_u16..=7_405).collect::<Vec<_>>();
        expected.extend(9_225..=9_234);
        expected.extend(18_372..=18_403);
        expected.extend(19_372..=19_380);
        expected.sort_unstable();

        let mut actual = table.raycast_shapes.keys().copied().collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(
            actual, expected,
            "the correction map must cover exactly the pinned Vanilla states"
        );

        for state in actual {
            let shape_id = table.raycast_shapes[&state];
            let shape = &table.shapes[usize::from(shape_id)];
            assert!(
                !shape.is_empty(),
                "state {state} has an empty correction shape"
            );
            assert!(
                table.outline(i32::from(state), None, None).is_ok(),
                "state {state} must remain available to the OUTLINE query"
            );
            for bounds in shape {
                for axis in 0..3 {
                    assert!(
                        bounds.min[axis] >= 0.0 && bounds.max[axis] <= 1.0,
                        "state {state} correction geometry escaped its cell: {bounds:?}"
                    );
                    assert!(
                        bounds.min[axis] <= bounds.max[axis],
                        "state {state} has inverted correction bounds: {bounds:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn raycast_shape_corrects_only_the_face_and_preserves_outline_hit_point() {
        let table = OutlineTable::builtin().unwrap();
        let expected = [0.875, 0.8671875, 0.875];

        // Empty, water-filled (all three levels), lava and powder-snow
        // cauldrons share the same vanilla OUTLINE and raycast shapes.
        for state_id in 7_398..=7_405 {
            let mut world = GridWorld::new(-64, 384);
            world.set(0, 0, 0, state_id);

            let hit = table
                .raycast(
                    &world,
                    [-0.5, 1.125, -0.5],
                    [1.5, 0.75, 1.5],
                    RaycastOptions::default(),
                )
                .unwrap()
                .unwrap();

            assert_eq!(hit.block, (0, 0, 0));
            assert_eq!(hit.state_id, state_id);
            assert_eq!(hit.face, RayFace::Up, "state {state_id}");
            for axis in 0..3 {
                assert!(
                    (hit.point[axis] - expected[axis]).abs() < 1.0e-9,
                    "state {state_id}, axis {axis}: expected {}, got {}",
                    expected[axis],
                    hit.point[axis]
                );
            }
        }
    }

    #[test]
    fn hopper_raycast_shapes_correct_faces_for_every_horizontal_spout_direction() {
        let table = OutlineTable::builtin().unwrap();
        let cases = [
            (9_226, RayFace::North, [0.5, 0.5, 1.0 / 12.0]),
            (9_231, RayFace::North, [0.5, 0.5, 1.0 / 12.0]),
            (9_227, RayFace::South, [0.5, 0.5, 11.0 / 12.0]),
            (9_232, RayFace::South, [0.5, 0.5, 11.0 / 12.0]),
            (9_228, RayFace::West, [1.0 / 12.0, 0.5, 0.5]),
            (9_233, RayFace::West, [1.0 / 12.0, 0.5, 0.5]),
            (9_229, RayFace::East, [11.0 / 12.0, 0.5, 0.5]),
            (9_234, RayFace::East, [11.0 / 12.0, 0.5, 0.5]),
        ];

        for (state_id, expected_face, expected_point) in cases {
            let (start, end) = match expected_face {
                RayFace::North => ([0.5, 0.85, -0.5], [0.5, 0.25, 0.5]),
                RayFace::South => ([0.5, 0.85, 1.5], [0.5, 0.25, 0.5]),
                RayFace::West => ([-0.5, 0.85, 0.5], [0.5, 0.25, 0.5]),
                RayFace::East => ([1.5, 0.85, 0.5], [0.5, 0.25, 0.5]),
                _ => unreachable!("hopper case must use a horizontal facing"),
            };
            let mut world = GridWorld::new(-64, 384);
            world.set(0, 0, 0, state_id);

            let hit = table
                .raycast(&world, start, end, RaycastOptions::default())
                .unwrap()
                .unwrap_or_else(|| panic!("hopper state {state_id} was missed"));

            assert_eq!(hit.state_id, state_id);
            assert_eq!(hit.face, expected_face, "hopper state {state_id}");
            for axis in 0..3 {
                assert!(
                    (hit.point[axis] - expected_point[axis]).abs() < 1.0e-9,
                    "hopper state {state_id}, axis {axis}: expected {}, got {}",
                    expected_point[axis],
                    hit.point[axis]
                );
            }
        }
    }

    #[test]
    fn composter_ray_shape_corrects_top_entry_while_preserving_inner_wall_hit() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(0, 0, 0, 19_372); // empty composter

        // Enter through the open top, then meet the inner west wall. The
        // raycast shape is a full cube, so Vanilla corrects the face to Up
        // while retaining the later OUTLINE intersection on the wall.
        let hit = table
            .raycast(
                &world,
                [1.25, 2.0, 0.5],
                [-0.25, 0.0, 0.5],
                RaycastOptions::default(),
            )
            .unwrap()
            .unwrap();

        assert_eq!(hit.state_id, 19_372);
        assert_eq!(hit.face, RayFace::Up);
        let expected = [0.125, 0.5, 0.5];
        for axis in 0..3 {
            assert!(
                (hit.point[axis] - expected[axis]).abs() < 1.0e-9,
                "axis {axis}: expected {}, got {}",
                expected[axis],
                hit.point[axis]
            );
        }
    }

    #[test]
    fn scaffolding_ray_shape_corrects_empty_gap_entry_to_cube_face() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(0, 0, 0, 18_372);

        // Enter the full-cube raycast shape through an empty gap, then hit
        // the north-west support post. The corrected face is West, but the
        // hit point must remain on the later OUTLINE intersection.
        let hit = table
            .raycast(
                &world,
                [-0.5, 0.5, 0.99],
                [1.5, 0.5, -1.81],
                RaycastOptions::default(),
            )
            .unwrap()
            .unwrap();

        assert_eq!(hit.state_id, 18_372);
        assert_eq!(hit.face, RayFace::West);
        let expected = [33.0 / 280.0, 0.5, 0.125];
        for axis in 0..3 {
            assert!(
                (hit.point[axis] - expected[axis]).abs() < 1.0e-9,
                "axis {axis}: expected {}, got {}",
                expected[axis],
                hit.point[axis]
            );
        }
    }

    #[test]
    fn block_outline_raycast_ignores_fluid_only_states() {
        let table = OutlineTable::builtin().unwrap();
        let states = (80_i32..=95)
            .chain(96..=111)
            .chain(12_960..=12_961);

        for state_id in states {
            let mut world = GridWorld::new(-64, 384);
            world.set(0, 0, 0, state_id);

            let hit = table
                .raycast(
                    &world,
                    [-0.5, 0.5, 0.5],
                    [1.5, 0.5, 0.5],
                    RaycastOptions::default(),
                )
                .unwrap();

            assert!(
                hit.is_none(),
                "fluid-only block state {state_id} must not create a block-outline hit"
            );
        }
    }

    #[test]
    fn waterlogged_slab_remains_targetable_by_its_block_outline() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(0, 0, 0, 11_165); // bottom oak slab, waterlogged=true

        let hit = table
            .raycast(
                &world,
                [0.5, 0.25, -0.5],
                [0.5, 0.25, 0.5],
                RaycastOptions::default(),
            )
            .unwrap()
            .expect("waterlogged slab must retain its block OUTLINE");

        assert_eq!(hit.block, (0, 0, 0));
        assert_eq!(hit.state_id, 11_165);
        assert_eq!(hit.face, RayFace::North);
        assert_eq!(hit.point, [0.5, 0.25, 0.0]);
    }

    #[test]
    fn every_positional_offset_matches_official_vanilla_samples() {
        let table = OutlineTable::builtin().unwrap();
        let asset: serde_json::Value = serde_json::from_str(super::BUILTIN_OUTLINES).unwrap();
        let positions = asset["offsetSamplePositions"]
            .as_array()
            .expect("official offset sample positions");
        let samples = asset["offsetSamples"]
            .as_array()
            .expect("official offset samples");
        assert_eq!(positions.len(), 4);
        assert_eq!(samples.len(), 87);
        assert_eq!(table.position_offsets.len(), samples.len());

        for row in samples {
            let fields = row.as_array().expect("offset sample row");
            let state = u16::try_from(fields[0].as_u64().unwrap()).unwrap();
            let parameters = *table
                .position_offsets
                .get(&state)
                .expect("offset sample state has parameters");
            let per_position = fields[1].as_array().expect("per-position offset samples");
            assert_eq!(per_position.len(), positions.len());

            for (sample_index, (raw_position, raw_expected)) in
                positions.iter().zip(per_position).enumerate()
            {
                let xyz = raw_position.as_array().expect("sample position");
                let position = [
                    i32::try_from(xyz[0].as_i64().unwrap()).unwrap(),
                    i32::try_from(xyz[1].as_i64().unwrap()).unwrap(),
                    i32::try_from(xyz[2].as_i64().unwrap()).unwrap(),
                ];
                let expected_xyz = raw_expected.as_array().expect("expected offset vector");
                let expected = [
                    expected_xyz[0].as_f64().unwrap(),
                    expected_xyz[1].as_f64().unwrap(),
                    expected_xyz[2].as_f64().unwrap(),
                ];
                let actual = super::vanilla_outline_offset(position, parameters);
                for axis in 0..3 {
                    assert!(
                        (actual[axis] - expected[axis]).abs() <= 1.0e-12,
                        "state {state}, sample {sample_index}, axis {axis}: actual {}, vanilla {}",
                        actual[axis],
                        expected[axis]
                    );
                }
            }
        }
    }

    #[test]
    fn raycast_translates_position_dependent_outline_before_intersection() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.set(91, 17, -31, 39); // mangrove_propagule, an XZ-offset outline state

        // Vanilla's extracted offset at (91, 17, -31) is
        // (-0.0833333283662796, 0, -0.04999999701976776).
        let shifted_x = 91.0 + 0.5 - 0.0833333283662796;
        let shifted_y = 17.9;
        let hit = table
            .raycast(
                &world,
                [shifted_x, shifted_y, -33.0],
                [shifted_x, shifted_y, -29.0],
                RaycastOptions::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(hit.block, (91, 17, -31));
        assert_eq!(hit.state_id, 39);
        assert_eq!(hit.face, RayFace::North);
        assert!((hit.point[2] - (-31.0 + 0.4375 - 0.04999999701976776)).abs() < 1.0e-9);

        // This ray would intersect the unshifted outline, but lies outside
        // Vanilla's translated outline and therefore must miss.
        let unshifted_ray = table
            .raycast(
                &world,
                [91.5, shifted_y, -33.0],
                [91.5, shifted_y, -29.0],
                RaycastOptions::default(),
            )
            .unwrap();
        assert!(unshifted_ray.is_none());
    }

    #[test]
    fn positionless_outline_api_fails_closed_for_offset_and_out_of_cell_shapes() {
        let table = OutlineTable::builtin().unwrap();
        assert!(matches!(
            table.outline(39, None, None),
            Err(RaycastError::UnsupportedState {
                reason: UnsupportedOutline::PositionalOffset,
                ..
            })
        ));
        assert!(matches!(
            table.outline(2_023, None, None),
            Err(RaycastError::UnsupportedState {
                reason: UnsupportedOutline::OutOfCell,
                ..
            })
        ));
    }

    #[test]
    fn raycast_hits_out_of_cell_outlines_from_all_six_face_neighbours() {
        let table = OutlineTable::builtin().unwrap();
        let cases = [
            (
                2_025,
                [0.5, 0.5, 1.9],
                [0.5, 0.5, 1.1],
                RayFace::South,
                [0.5, 0.5, 1.25],
            ),
            (
                2_033,
                [0.5, 0.5, -0.9],
                [0.5, 0.5, -0.1],
                RayFace::North,
                [0.5, 0.5, -0.25],
            ),
            (
                2_029,
                [-0.9, 0.5, 0.5],
                [-0.1, 0.5, 0.5],
                RayFace::West,
                [-0.25, 0.5, 0.5],
            ),
            (
                2_037,
                [1.9, 0.5, 0.5],
                [1.1, 0.5, 0.5],
                RayFace::East,
                [1.25, 0.5, 0.5],
            ),
            (
                2_041,
                [0.5, -0.9, 0.5],
                [0.5, -0.1, 0.5],
                RayFace::Down,
                [0.5, -0.25, 0.5],
            ),
            (
                2_045,
                [0.5, 1.9, 0.5],
                [0.5, 1.1, 0.5],
                RayFace::Up,
                [0.5, 1.25, 0.5],
            ),
        ];

        for (state_id, start, end, expected_face, expected_point) in cases {
            let mut world = GridWorld::new(-64, 384);
            world.set(0, 0, 0, state_id);
            let hit = table
                .raycast(&world, start, end, RaycastOptions::default())
                .unwrap_or_else(|error| panic!("state {state_id} raycast failed: {error}"))
                .unwrap_or_else(|| panic!("state {state_id} out-of-cell outline was missed"));

            assert_eq!(hit.block, (0, 0, 0), "state {state_id}");
            assert_eq!(hit.state_id, state_id, "state {state_id}");
            assert_eq!(hit.face, expected_face, "state {state_id}");
            for axis in 0..3 {
                assert!(
                    (hit.point[axis] - expected_point[axis]).abs() < 1.0e-9,
                    "state {state_id}, axis {axis}: {:?}",
                    hit.point
                );
            }
        }
    }

    #[test]
    fn raycast_checks_diagonal_neighbour_for_position_offset_protrusion() {
        let table = OutlineTable::builtin().unwrap();
        // The pinned Vanilla position hash at (-100, 14) produces +0.25 X
        // and +0.25 Z offsets for bamboo, moving its outline into the
        // diagonally adjacent cell.
        let mut world = GridWorld::new(-64, 384);
        world.set(-100, 0, 14, 12_949);

        let hit = table
            .raycast(
                &world,
                [-98.9, 0.5, 15.1],
                [-99.0, 0.5, 15.0],
                RaycastOptions::default(),
            )
            .unwrap()
            .expect("diagonal bamboo outline must be detected");

        assert_eq!(hit.block, (-100, 0, 14));
        assert_eq!(hit.state_id, 12_949);
        assert!((hit.point[0] - -98.9375).abs() < 1.0e-9);
        assert!((hit.point[2] - 15.0625).abs() < 1.0e-9);
    }

    #[test]
    fn raycast_fails_closed_when_an_intersecting_neighbour_cell_is_unloaded() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        world.mark_unloaded(0, 0, 0);

        assert!(matches!(
            table.raycast(
                &world,
                [0.5, 0.5, 1.9],
                [0.5, 0.5, 1.1],
                RaycastOptions::default(),
            ),
            Err(RaycastError::UnloadedBlock { x: 0, y: 0, z: 0 })
        ));
    }

    #[test]
    fn unloaded_nonintersecting_neighbour_does_not_abort_raycast() {
        let table = OutlineTable::builtin().unwrap();
        let mut world = GridWorld::new(-64, 384);
        // The neighbour is unloaded, but even a maximally extended Shulker
        // outline (0.5 blocks along one facing axis) ends before this ray.
        world.mark_unloaded(-1, 0, 1);

        assert!(
            table
                .raycast(
                    &world,
                    [0.75, 0.5, 1.9],
                    [0.75, 0.5, 1.1],
                    RaycastOptions::default(),
                )
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn out_of_cell_neighbour_search_is_bounded_to_one_cell_per_axis() {
        let table = OutlineTable::builtin().unwrap();
        assert_eq!(table.out_of_cell_below, [0.25, 0.25, 0.25]);
        assert_eq!(table.out_of_cell_above, [0.25, 0.25, 0.25]);
    }

    #[test]
    fn held_item_override_is_used_only_for_the_matching_item() {
        let table = OutlineTable::builtin().unwrap();
        assert_eq!(
            table.outline(10_367, Some(444), None).unwrap().len(),
            1,
            "the extracted light-held variant uses a full block outline"
        );
        assert_eq!(
            table.outline(10_367, None, None).unwrap(),
            table.outline(10_367, Some(1), None).unwrap(),
            "unrelated held items must retain the default outline"
        );
    }

    #[test]
    fn held_item_outline_checks_both_hands() {
        let table = OutlineTable::builtin().unwrap();
        let default_shape = table.outline(10_367, None, None).unwrap();
        let main_hand_shape = table.outline(10_367, Some(444), None).unwrap();
        let off_hand_shape = table.outline(10_367, None, Some(444)).unwrap();
        assert_eq!(main_hand_shape.len(), 1);
        assert_eq!(off_hand_shape, main_hand_shape);
        assert_ne!(default_shape, main_hand_shape);
    }

    #[test]
    fn malformed_tables_are_rejected() {
        let broken = r#"{
            "formatVersion":1,
            "minecraftVersion":"1.21.1",
            "maxState":0,
            "shapes":[[]],
            "stateShapes":[1],
            "held":[],
            "heldContextStates":[],
            "unsupportedStates":{
                "worldDependent":[],
                "interactionShape":[],
                "positionalOffset":[],
                "outOfCell":[]
            }
        }"#;
        assert!(matches!(
            OutlineTable::from_json(broken),
            Err(RaycastError::InvalidTable(_))
        ));
    }
}

#[cfg(test)]
mod shulker_outline_tests {
    use super::{OutlineTable, RayFace, RaycastError, RaycastOptions, UnsupportedOutline};
    use crate::world::{BlockView, GridWorld};

    struct ShulkerWorld {
        grid: GridWorld,
        progress: Option<f32>,
    }

    impl ShulkerWorld {
        fn new(state_id: i32, progress: Option<f32>) -> Self {
            let mut grid = GridWorld::new(-64, 384);
            grid.set(0, 0, 0, state_id);
            Self { grid, progress }
        }
    }

    impl BlockView for ShulkerWorld {
        fn block_state(&self, x: i32, y: i32, z: i32) -> Option<i32> {
            self.grid.block_state(x, y, z)
        }

        fn shulker_animation_progress(&self, x: i32, y: i32, z: i32) -> Option<f32> {
            if (x, y, z) == (0, 0, 0) {
                self.progress
            } else {
                None
            }
        }
    }

    #[test]
    fn dynamic_outline_extends_exactly_half_a_block_in_all_six_facings() {
        let table = OutlineTable::builtin().unwrap();
        let cases = [
            (
                0,
                [0.5, 0.5, -0.7],
                [0.5, 0.5, -0.2],
                [0.5, 0.5, -0.5],
                RayFace::North,
            ),
            (
                1,
                [1.7, 0.5, 0.5],
                [1.2, 0.5, 0.5],
                [1.5, 0.5, 0.5],
                RayFace::East,
            ),
            (
                2,
                [0.5, 0.5, 1.7],
                [0.5, 0.5, 1.2],
                [0.5, 0.5, 1.5],
                RayFace::South,
            ),
            (
                3,
                [-0.7, 0.5, 0.5],
                [-0.2, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
                RayFace::West,
            ),
            (
                4,
                [0.5, 1.7, 0.5],
                [0.5, 1.2, 0.5],
                [0.5, 1.5, 0.5],
                RayFace::Up,
            ),
            (
                5,
                [0.5, -0.7, 0.5],
                [0.5, -0.2, 0.5],
                [0.5, -0.5, 0.5],
                RayFace::Down,
            ),
        ];

        for (facing, start, end, expected_point, expected_face) in cases {
            let world = ShulkerWorld::new(12562 + facing, Some(1.0));
            let hit = table
                .raycast(&world, start, end, RaycastOptions::default())
                .unwrap()
                .unwrap_or_else(|| panic!("facing {facing} must hit its extended outline"));
            assert_eq!(hit.block, (0, 0, 0), "facing {facing}");
            assert_eq!(hit.state_id, 12562 + facing, "facing {facing}");
            assert_eq!(hit.face, expected_face, "facing {facing}");
            for axis in 0..3 {
                assert!(
                    (hit.point[axis] - expected_point[axis]).abs() <= 1.0e-9,
                    "facing {facing}, axis {axis}: {:?} != {:?}",
                    hit.point,
                    expected_point
                );
            }
        }
    }

    #[test]
    fn closed_or_missing_shulker_context_uses_the_full_cube_fallback() {
        let table = OutlineTable::builtin().unwrap();
        let start = [1.7, 0.5, 0.5];
        let end = [1.2, 0.5, 0.5];

        for progress in [Some(0.0), None] {
            let world = ShulkerWorld::new(12563, progress);
            assert_eq!(
                table
                    .raycast(&world, start, end, RaycastOptions::default())
                    .unwrap(),
                None
            );
        }
    }

    #[test]
    fn a_ray_through_an_unloaded_possible_shulker_extension_fails_closed() {
        let table = OutlineTable::builtin().unwrap();
        let mut grid = GridWorld::new(-64, 384);
        grid.mark_unloaded(0, 0, 0);
        let world = grid;
        let result = table.raycast(
            &world,
            [1.7, 0.5, 0.5],
            [1.2, 0.5, 0.5],
            RaycastOptions::default(),
        );
        assert!(matches!(
            result,
            Err(RaycastError::UnloadedBlock { x: 0, y: 0, z: 0 })
        ));
    }

    #[test]
    fn invalid_shulker_animation_progress_is_not_silently_clamped() {
        let table = OutlineTable::builtin().unwrap();
        let world = ShulkerWorld::new(12563, Some(f32::NAN));
        assert!(matches!(
            table.raycast(
                &world,
                [1.7, 0.5, 0.5],
                [1.2, 0.5, 0.5],
                RaycastOptions::default()
            ),
            Err(RaycastError::UnsupportedState {
                state_id: 12563,
                reason: UnsupportedOutline::WorldDependent
            })
        ));
    }

    #[test]
    fn public_static_outline_api_still_requires_world_context() {
        let table = OutlineTable::builtin().unwrap();
        assert!(matches!(
            table.outline(12562, None, None),
            Err(RaycastError::UnsupportedState {
                state_id: 12562,
                reason: UnsupportedOutline::WorldDependent
            })
        ));
    }
}
