//! Vanilla 1.21.1 player movement, in vanilla units.
//!
//! This is a port of the Python reference in `mcagent/player/physics.py`, which
//! was validated against a live 1.21.1 server (see the numbers in its module
//! docstring). The point of having it in Rust is that the *planner* has to agree
//! with the *executor*: an A* that believes it can jump three blocks is worse
//! than no A* at all, so the edge costs in [`crate::astar`] are produced by
//! actually simulating the move with these functions.
//!
//! Constants, in blocks per tick at 20 tps:
//!
//! * box 0.6 x 1.8, centred on x/z, feet at `y`;
//! * gravity 0.08, then `vy *= 0.98`;
//! * horizontal drag 0.98 airborne, 0.6 * 0.91 = 0.546 on the ground;
//! * ground acceleration 0.1 * speed ratio, air 0.02, sprint x1.3, sneak x0.3;
//! * jump sets `vy = 0.42`, apex 1.23 blocks;
//! * collisions resolve **Y, then X, then Z**, then a step-up retry;
//! * step height 0.6, so a slab or a stair is walked onto without a jump and a
//!   full block still needs one.
//!
//! Terminal speeds fall out of `accel / (1 - drag)`: walk 0.22, sprint 0.286.
//!
//! Two deliberate differences from the Python reference, both documented where
//! they apply: airborne horizontal speed is capped (see [`AIR_SPEED_LIMIT`]), and
//! swimming holds the jump input for as long as the player is in liquid instead
//! of for a single tick, because one tick of `+0.06` cannot lift a sinking box.
//!
//! Collision uses the real per-state shape table (see [`crate::blocks`]), not one
//! cube per block. That changes what "standing" even means: a bottom slab is half
//! a block, so the feet of a player on one are at `y + 0.5` inside the slab's own
//! cell. [`Physics::surface_height`] answers "what is the floor of this cell",
//! which is the only question that has one answer no matter how odd the shape is.

use crate::blocks::BlockTable;
use crate::world::BlockView;

pub const PLAYER_WIDTH: f64 = 0.6;
pub const PLAYER_HEIGHT: f64 = 1.8;
pub const EYE_HEIGHT: f64 = 1.62;
/// `generic.movement_speed` base, read from a live server.
pub const PLAYER_SPEED: f64 = 0.1;
pub const GRAVITY: f64 = 0.08;
pub const DRAG_AIR_XZ: f64 = 0.98;
pub const DRAG_GROUND_XZ: f64 = 0.6 * 0.91;
pub const DRAG_Y: f64 = 0.98;
pub const ACCEL_GROUND: f64 = 0.1;
pub const ACCEL_AIR: f64 = 0.02;
pub const SPRINT_FACTOR: f64 = 1.3;
pub const SNEAK_FACTOR: f64 = 0.3;
pub const JUMP_VELOCITY: f64 = 0.42;
/// Vanilla's `generic.step_height`: 0.6 blocks, which is exactly one slab or one
/// stair and *not* a full block.
///
/// Now that slabs and stairs have their real shapes, this constant is what makes
/// them walkable instead of walls: a 0.5-high surface is inside the step budget,
/// so [`Physics::try_step_up`] lifts the player onto it. A full block is not, so
/// it still needs a jump — which is exactly what a vanilla player does.
pub const STEP_HEIGHT: f64 = 0.6;
pub const FLY_DRAG: f64 = 0.98;
pub const FLY_ACCELERATION: f64 = 0.1;
pub const SWIM_ACCELERATION: f64 = 0.02;
pub const SWIM_GRAVITY: f64 = 0.04;
pub const WATER_DRAG_XZ: f64 = 0.8;
pub const WATER_DRAG_Y: f64 = 0.8;
pub const EPSILON: f64 = 1.0e-7;

/// Tolerance for "the feet are resting on this surface", in blocks.
///
/// Not [`EPSILON`]: after a clip the feet land on the surface through a chain of
/// float subtractions, so a few ulps of drift are normal. 1 mm is far smaller
/// than any real gap and far larger than any drift.
pub const GROUND_TOLERANCE: f64 = 1.0e-3;

/// Upper bound on horizontal speed while airborne, in blocks per tick.
///
/// This is the ground terminal sprint speed, `0.13 / (1 - 0.546) = 0.286`, and
/// it exists as an explicit guard rather than as an accident of the constants. A
/// raw air acceleration of `0.02` combined with `0.98` drag converges to
/// `0.02 / 0.02 = 1.0` block/tick — 20 blocks per second — which no vanilla
/// client does. The Python reference was validated on the ground (walk 0.22,
/// sprint 0.286 against a live server); its airborne branch was never measured
/// the same way, so this crate refuses to *overestimate* air travel. A planner
/// that believes a jump clears more than it does routes the bot off cliffs, and
/// the whole point of simulating edges is to not do that.
pub const AIR_SPEED_LIMIT: f64 = 0.286;

/// Axis-aligned box in world blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

impl Aabb {
    pub fn at(x: f64, y: f64, z: f64, width: f64, height: f64) -> Self {
        let half = width / 2.0;
        Self {
            min_x: x - half,
            min_y: y,
            min_z: z - half,
            max_x: x + half,
            max_y: y + height,
            max_z: z + half,
        }
    }

    pub fn inflated(self, x: f64, y: f64, z: f64) -> Self {
        Self {
            min_x: self.min_x - x,
            min_y: self.min_y - y,
            min_z: self.min_z - z,
            max_x: self.max_x + x,
            max_y: self.max_y + y,
            max_z: self.max_z + z,
        }
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
            && self.min_z < other.max_z
            && self.max_z > other.min_z
    }

    #[inline]
    fn axis(&self, index: usize) -> (f64, f64) {
        match index {
            0 => (self.min_x, self.max_x),
            1 => (self.min_y, self.max_y),
            _ => (self.min_z, self.max_z),
        }
    }

    #[inline]
    fn span(&self, index: usize, low: bool) -> f64 {
        let (min, max) = self.axis(index);
        if low { min } else { max }
    }
}

/// Direction input to a `(dx, dz)` unit-ish vector.
///
/// Minecraft yaw is 0 = south (+Z) and grows toward west, so facing is
/// `(-sin, cos)` and the positive strafe direction is `(-cos, -sin)`.
pub fn input_vector(yaw: f64, forward: f64, strafe: f64) -> (f64, f64) {
    let rad = yaw.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    (
        forward * -sin + strafe * -cos,
        forward * cos + strafe * -sin,
    )
}

/// One tick's worth of integration, shared by [`Physics::tick`] and the step-up
/// settle so both use the same friction-then-acceleration ordering.
///
/// `grounded` decides the friction and acceleration constants; the caller has
/// already decided whether the player is in liquid.
fn integrate(velocity: [f64; 3], ax: f64, az: f64, grounded: bool, input: &TickInput) -> [f64; 3] {
    let friction = if grounded {
        DRAG_GROUND_XZ
    } else {
        DRAG_AIR_XZ
    };
    let mut vx = velocity[0] * friction;
    let mut vz = velocity[2] * friction;
    let mut vy = (velocity[1] - GRAVITY) * DRAG_Y;

    let accel = if grounded {
        ACCEL_GROUND
            * if input.sprint { SPRINT_FACTOR } else { 1.0 }
            * if input.sneak { SNEAK_FACTOR } else { 1.0 }
    } else {
        ACCEL_AIR
    };
    vx += ax * accel;
    vz += az * accel;

    if !grounded {
        let horizontal = (vx * vx + vz * vz).sqrt();
        if horizontal > AIR_SPEED_LIMIT {
            let scale = AIR_SPEED_LIMIT / horizontal;
            vx *= scale;
            vz *= scale;
        }
    }
    if grounded && input.jump {
        vy = JUMP_VELOCITY;
    }
    [vx, vy, vz]
}

/// Result of one simulated tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub on_ground: bool,
    /// Set when the tick ended in water or lava, for the planner's cost model.
    pub in_liquid: bool,
}

/// Inputs for one tick. Defaults describe "stand still".
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TickInput {
    pub forward: f64,
    pub strafe: f64,
    pub yaw: f64,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    pub flying: bool,
}

/// Steps a player-shaped box through a world.
///
/// Cell queries walk the shape table and test boxes directly instead of building
/// a `Vec` of colliders. That matters: `supported` runs every simulated tick, an
/// A* expansion simulates up to 24 moves of up to 40 ticks each, and a `Vec` per
/// query turned a 9000-node search from seconds into minutes.
pub struct Physics<'a, V: BlockView + ?Sized> {
    world: &'a V,
    table: &'a BlockTable,
    width: f64,
    height: f64,
    step_height: f64,
    buffer_vertical: Vec<Aabb>,
    buffer_horizontal: Vec<Aabb>,
}

impl<'a, V: BlockView + ?Sized> Physics<'a, V> {
    pub fn new(world: &'a V, table: &'a BlockTable) -> Self {
        Self {
            world,
            table,
            width: PLAYER_WIDTH,
            height: PLAYER_HEIGHT,
            step_height: STEP_HEIGHT,
            buffer_vertical: Vec::with_capacity(32),
            buffer_horizontal: Vec::with_capacity(32),
        }
    }

    pub fn with_size(mut self, width: f64, height: f64, step_height: f64) -> Self {
        self.width = width;
        self.height = height;
        self.step_height = step_height;
        self
    }

    pub fn box_at(&self, position: [f64; 3]) -> Aabb {
        Aabb::at(
            position[0],
            position[1],
            position[2],
            self.width,
            self.height,
        )
    }

    /// Visit every collider of one cell, in world coordinates.
    ///
    /// An unloaded cell yields one full cube: the client does not know what is
    /// there, and "unknown" has to behave like a wall rather than like air.
    /// Returning `true` from `visit` stops the walk early.
    #[inline]
    fn for_each_cell_box<F>(&self, x: i32, y: i32, z: i32, mut visit: F) -> bool
    where
        F: FnMut(&Aabb) -> bool,
    {
        let (state, shape) = match self.world.block_state(x, y, z) {
            None => {
                let wall = Aabb {
                    min_x: f64::from(x),
                    min_y: f64::from(y),
                    min_z: f64::from(z),
                    max_x: f64::from(x + 1),
                    max_y: f64::from(y + 1),
                    max_z: f64::from(z + 1),
                };
                return visit(&wall);
            }
            Some(state) => (state, self.table.shape(state)),
        };
        let _ = state;
        let (base_x, base_y, base_z) = (f64::from(x), f64::from(y), f64::from(z));
        for piece in shape {
            let piece = Aabb {
                min_x: base_x + piece.min(0),
                min_y: base_y + piece.min(1),
                min_z: base_z + piece.min(2),
                max_x: base_x + piece.max(0),
                max_y: base_y + piece.max(1),
                max_z: base_z + piece.max(2),
            };
            if visit(&piece) {
                return true;
            }
        }
        false
    }

    /// Collect every collider overlapping `area` into `out`.
    ///
    /// The area is clipped to the movement envelope vanilla needs: the box plus
    /// one block of slack in each direction, never more. Growing the query with
    /// `|velocity| + 1` instead — as the Python reference does — scans up to 4x4x4
    /// cells per axis for a fast fall, and an A* expansion simulates dozens of
    /// moves, so the cost multiplies into minutes.
    fn collect(&self, area: Aabb, out: &mut Vec<Aabb>) {
        out.clear();
        // Expand by one cell on every axis. A collider is *not* confined to its own
        // cell: a fence reaches 1.5 blocks, so the box owned by the cell below pokes
        // up into the cell above, and a few plants (bamboo, chains, lily pads) sit
        // on a 1/32 grid that spills sideways. Scanning only the cells the swept box
        // touches misses those boxes, and a missed box is a wall that does not exist.
        let x0 = area.min_x.floor() as i32 - 1;
        let x1 = area.max_x.ceil() as i32 + 1;
        let y0 = area.min_y.floor() as i32 - 1;
        let y1 = area.max_y.ceil() as i32 + 1;
        let z0 = area.min_z.floor() as i32 - 1;
        let z1 = area.max_z.ceil() as i32 + 1;
        for x in x0..x1 {
            for z in z0..z1 {
                for y in y0..y1 {
                    self.for_each_cell_box(x, y, z, |piece| {
                        out.push(*piece);
                        false
                    });
                }
            }
        }
    }

    /// True when `body` overlaps no collider.
    fn free_box(&self, body: Aabb) -> bool {
        // Same one-cell expansion as `collect`: a tall collider (fence, wall, chain)
        // belongs to the cell below the body but reaches into it, and only the cell
        // that owns it can report it.
        let x0 = body.min_x.floor() as i32 - 1;
        let x1 = (body.max_x - EPSILON).floor() as i32 + 1;
        let z0 = body.min_z.floor() as i32 - 1;
        let z1 = (body.max_z - EPSILON).floor() as i32 + 1;
        let y0 = body.min_y.floor() as i32 - 1;
        let y1 = (body.max_y - EPSILON).floor() as i32 + 1;
        for x in x0..=x1 {
            for z in z0..=z1 {
                for y in y0..=y1 {
                    if self.for_each_cell_box(x, y, z, |piece| piece.intersects(&body)) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// True when the player box at `position` overlaps no geometry.
    pub fn free(&self, position: [f64; 3]) -> bool {
        self.free_box(self.box_at(position))
    }

    /// Highest collider top that belongs to the cell `(x, y, z)`, in world y.
    ///
    /// The answer is the surface a player whose feet are in this cell is standing
    /// on. Boxes are scanned in the cell itself and in the cell below, because a
    /// fence reaches 1.5 blocks and therefore pokes up into the cell above.
    ///
    /// The valid window is `[y, y + 1)`: a top at exactly `y` is the floor of this
    /// cell (normal flat ground), and a top at exactly `y + 1` belongs to the cell
    /// above, which is why it is excluded — otherwise every full block would be
    /// both "the ground under node y+1" and "the ground under node y".
    ///
    /// Returns `None` when the cell is unloaded (unknown terrain is never a floor)
    /// or when nothing is under the footprint at all.
    pub fn surface_height(&self, x: i32, y: i32, z: i32) -> Option<f64> {
        // Unknown terrain is never a floor. `?` on the state lookup says exactly
        // that and keeps the "unloaded" decision in one place.
        self.world.block_state(x, y, z)?;
        let foot_min_x = f64::from(x) + 0.5 - self.width / 2.0;
        let foot_max_x = f64::from(x) + 0.5 + self.width / 2.0;
        let foot_min_z = f64::from(z) + 0.5 - self.width / 2.0;
        let foot_max_z = f64::from(z) + 0.5 + self.width / 2.0;
        let low = f64::from(y) - EPSILON;
        let high = f64::from(y) + 1.0 - EPSILON;

        let mut best: Option<f64> = None;
        for cell_y in [y - 1, y] {
            // An unloaded cell blocks movement (see `for_each_cell_box`) but it is
            // not a *floor*: standing on the top of unknown terrain is exactly the
            // "walk off the edge of the loaded world" failure this crate exists to
            // prevent, so it is skipped rather than treated as solid ground.
            if self.world.block_state(x, cell_y, z).is_none() {
                continue;
            }
            self.for_each_cell_box(x, cell_y, z, |piece| {
                if piece.max_x <= foot_min_x || piece.min_x >= foot_max_x {
                    return false;
                }
                if piece.max_z <= foot_min_z || piece.min_z >= foot_max_z {
                    return false;
                }
                let top = piece.max_y;
                if top < low || top >= high {
                    return false;
                }
                best = Some(match best {
                    Some(current) => current.max(top),
                    None => top,
                });
                false
            });
        }
        best
    }

    /// Feet position of a player standing in cell `(x, y, z)`.
    ///
    /// Centred on x/z, at whatever height the shapes say the floor is. This is
    /// the only correct way to start a simulation: a slab floor is not at `y`.
    pub fn feet_position(&self, x: i32, y: i32, z: i32) -> Option<[f64; 3]> {
        let surface = self.surface_height(x, y, z)?;
        Some([f64::from(x) + 0.5, surface, f64::from(z) + 0.5])
    }

    /// True when one collision box owned by this block supports the player's
    /// horizontal footprint at the current feet height.
    #[inline]
    fn cell_supports_footprint(&self, x: i32, z: i32, y: i32, body: Aabb, feet_y: f64) -> bool {
        // Unloaded cells are walls, not known geometry that can support feet.
        if self.world.block_state(x, y, z).is_none() {
            return false;
        }

        let mut supported = false;
        self.for_each_cell_box(x, y, z, |piece| {
            let horizontal_overlap = piece.max_x > body.min_x + EPSILON
                && piece.min_x < body.max_x - EPSILON
                && piece.max_z > body.min_z + EPSILON
                && piece.min_z < body.max_z - EPSILON;
            let top_matches = (piece.max_y - feet_y).abs() <= GROUND_TOLERANCE;
            if horizontal_overlap && top_matches {
                supported = true;
                return true;
            }
            false
        });
        supported
    }

    /// True when any part of the player's horizontal footprint is supported
    /// at the current feet height.
    ///
    /// Vanilla collision does not require the player's centre to sit over a
    /// particular block: a small but non-zero overlap with a neighbouring floor
    /// is enough to keep the box grounded. Collision shapes may also extend
    /// outside the cell that owns them (for example, a piston head). Search the
    /// cells under the footprint first, then one surrounding ring only if needed.
    /// Unknown cells are never accepted as support.
    pub fn supported(&self, position: [f64; 3]) -> bool {
        let body = self.box_at(position);
        let x0 = body.min_x.floor() as i32;
        let x1 = (body.max_x - EPSILON).floor() as i32;
        let z0 = body.min_z.floor() as i32;
        let z1 = (body.max_z - EPSILON).floor() as i32;
        let feet_y = position[1];
        let y = (feet_y + EPSILON).floor() as i32;

        // Fast path: most grounded positions overlap their supporting block
        // directly, so do not pay for the overhang search on ordinary terrain.
        for x in x0..=x1 {
            for z in z0..=z1 {
                if [y - 1, y]
                    .into_iter()
                    .any(|cell_y| self.cell_supports_footprint(x, z, cell_y, body, feet_y))
                {
                    return true;
                }
            }
        }

        // Shape coordinates are stored in 1/32-block units and the pinned
        // 1.21.1 table permits boxes to protrude up to one cell from their owner.
        // Exact AABB overlap below filters this conservative one-cell candidate
        // ring; cells already checked by the fast path are skipped.
        for x in (x0 - 1)..=(x1 + 1) {
            for z in (z0 - 1)..=(z1 + 1) {
                if (x0..=x1).contains(&x) && (z0..=z1).contains(&z) {
                    continue;
                }
                if [y - 1, y]
                    .into_iter()
                    .any(|cell_y| self.cell_supports_footprint(x, z, cell_y, body, feet_y))
                {
                    return true;
                }
            }
        }
        false
    }

    /// True when the player can stand in this cell: a floor under the feet, free
    /// body space, and nothing that hurts.
    ///
    /// A water cell is occupiable without a solid floor when the full player box
    /// has loaded, clear, non-hazardous space. Lava is never a safe standing goal.
    pub fn standable(&self, x: i32, y: i32, z: i32) -> bool {
        let Some(feet_state) = self.world.block_state(x, y, z) else {
            return false;
        };
        let feet_info = self.table.info(feet_state);
        if feet_info.is_hazard() || feet_info.is_lava() {
            return false;
        }
        let feet = if feet_info.is_liquid() {
            // A swimmer does not need a solid floor, but still needs enough
            // collision-free, loaded body space to occupy this cell safely.
            [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5]
        } else {
            let Some(feet) = self.feet_position(x, y, z) else {
                return false;
            };
            feet
        };
        if !self.free(feet) {
            return false;
        }

        // Check every loaded cell overlapped by the full player box for hazards.
        // Collision-free geometry alone is insufficient for fire-like blocks.
        let body = self.box_at(feet);
        let x0 = body.min_x.floor() as i32;
        let x1 = (body.max_x - EPSILON).floor() as i32;
        let y0 = body.min_y.floor() as i32;
        let y1 = (body.max_y - EPSILON).floor() as i32;
        let z0 = body.min_z.floor() as i32;
        let z1 = (body.max_z - EPSILON).floor() as i32;
        for cell_x in x0..=x1 {
            for cell_y in y0..=y1 {
                for cell_z in z0..=z1 {
                    let Some(state) = self.world.block_state(cell_x, cell_y, cell_z) else {
                        return false;
                    };
                    if self.table.info(state).is_hazard() {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// True when any of the cells the player's body occupies is liquid.
    pub fn in_liquid(&self, position: [f64; 3]) -> bool {
        let feet = position[1].floor() as i32;
        let head = (position[1] + self.height - 0.05).floor() as i32;
        let x = position[0].floor() as i32;
        let z = position[2].floor() as i32;
        (feet..=head).any(|y| match self.world.block_state(x, y, z) {
            Some(state) => self.table.info(state).is_liquid(),
            None => false,
        })
    }

    /// Shorten `distance` along `index` to the first solid surface.
    ///
    /// Only boxes wholly beyond the moving face count — vanilla's rule, and what
    /// keeps a player momentarily inside geometry from being flung sideways.
    fn clip(&self, area: Aabb, index: usize, distance: f64, boxes: &[Aabb]) -> f64 {
        if distance == 0.0 {
            return 0.0;
        }
        let mut distance = distance;
        let others: Vec<usize> = (0..3).filter(|axis| *axis != index).collect();
        let area_first = area.axis(others[0]);
        let area_second = area.axis(others[1]);
        for other in boxes {
            let first = other.axis(others[0]);
            let second = other.axis(others[1]);
            if !(first.0 < area_first.1 && first.1 > area_first.0) {
                continue;
            }
            if !(second.0 < area_second.1 && second.1 > area_second.0) {
                continue;
            }
            if distance < 0.0 {
                let limit = other.span(index, false) - area.span(index, true);
                // Moving toward -index: a collider whose far face is at (or a hair
                // past) our near face is the one we are about to enter. The epsilon
                // absorbs the float dust a previous clip leaves behind; without it
                // `limit` comes out as +4.4e-16 and the player walks through.
                //
                // The bound is one-sided on purpose. A collider genuinely *behind*
                // us has a limit far above `EPSILON` and stays ignored, so the
                // epsilon can never pin a player against geometry they are moving
                // away from.
                if limit < EPSILON && limit > distance {
                    distance = limit.min(0.0);
                }
            } else {
                let limit = other.span(index, true) - area.span(index, false);
                // Mirror of the above, and the bug that mattered in practice: a
                // player resting against a wall sits at `2.0 - 0.3`, the next tick
                // computes `(2.0 - 0.3) + 0.3 = 2.0000000000000004`, and `limit`
                // becomes -4.4e-16. Rejecting that as "not beyond the face" is how
                // a walking bot passes through a fence.
                if limit > -EPSILON && limit < distance {
                    distance = limit.max(0.0);
                }
            }
        }
        distance
    }

    fn move_axis(
        &self,
        position: [f64; 3],
        velocity: [f64; 3],
        index: usize,
        boxes: &[Aabb],
    ) -> ([f64; 3], f64) {
        let clipped = self.clip(self.box_at(position), index, velocity[index], boxes);
        let mut moved = position;
        moved[index] += clipped;
        (moved, clipped)
    }

    /// Walk up onto a surface at most [`STEP_HEIGHT`] above the feet.
    ///
    /// This is vanilla's own algorithm, not an approximation of it: lift the box by
    /// the step height, retry the *same* horizontal displacement from up there, and
    /// if that travels further than the blocked move did, keep it and drop back
    /// down until something stops the fall. The result is feet resting on the new
    /// surface, still at the player's own x/z — no snapping to a cell centre.
    ///
    /// The lift-then-drop ordering is what makes stairs work. A stair is two
    /// boxes: the lower half (0..0.5) over the whole footprint and the upper half
    /// (0.5..1.0) over one side. Walking up it is two separate steps inside the
    /// *same* cell, so any model that decides the landing position from the cell
    /// alone either teleports the player to the centre (and into the upper half) or
    /// calls the stair a wall.
    ///
    /// `blocked` is how far the plain horizontal move got; a step is only taken
    /// when the raised move genuinely goes further, which is vanilla's condition
    /// for accepting it.
    fn try_step_up(
        &mut self,
        position: [f64; 3],
        velocity: [f64; 3],
        blocked: (f64, f64),
        sweep: (f64, f64),
    ) -> Option<([f64; 3], [f64; 3])> {
        let [vx, _, vz] = velocity;
        let lift = self.step_height;
        if lift <= 0.0 {
            return None;
        }
        let raised = [position[0], position[1] + lift, position[2]];
        // No headroom to stand up into: this is a ceiling, not a step.
        if !self.free(raised) {
            return None;
        }

        let area = self.box_at(raised).inflated(sweep.0, 0.0, sweep.1);
        let mut boxes = std::mem::take(&mut self.buffer_horizontal);
        self.collect(area, &mut boxes);
        let (raised, dx) = self.move_axis(raised, [vx, 0.0, vz], 0, &boxes);
        let (raised, dz) = self.move_axis(raised, [0.0, 0.0, vz], 2, &boxes);
        self.buffer_horizontal = boxes;

        // Vanilla accepts the step only if it actually got further horizontally.
        // Without this test a player pressed against a two-block wall would be
        // lifted 0.6 and dropped again every tick, which reads as jitter.
        if dx.abs() + dz.abs() <= blocked.0.abs() + blocked.1.abs() + EPSILON {
            return None;
        }

        let area = self.box_at(raised).inflated(sweep.0, lift, sweep.1);
        let mut boxes = std::mem::take(&mut self.buffer_vertical);
        self.collect(area, &mut boxes);
        let (dropped, dy) = self.move_axis(raised, [0.0, -lift, 0.0], 1, &boxes);
        self.buffer_vertical = boxes;

        // A step that ends in mid-air is a fall, and the caller already handles
        // falls; report it as a step only when something caught the box.
        if (dy + lift).abs() <= EPSILON {
            return None;
        }
        // The whole climb must fit in one step height. Without this the retry can
        // chain: 0 -> 0.6 -> 1.2 -> 1.8 over consecutive ticks, and a bot walks up
        // a 1.5-block fence as if it were a staircase. Step height is a budget for
        // *one* move, measured from where the feet started, so the check is against
        // `position`, not against the raised box.
        if dropped[1] - position[1] > self.step_height + EPSILON {
            return None;
        }
        Some((dropped, [dx, dy, dz]))
    }

    /// Resolve a displacement along Y, then X, then Z, then retry with a step.
    fn move_box(
        &mut self,
        position: [f64; 3],
        velocity: [f64; 3],
        allow_step: bool,
    ) -> ([f64; 3], [f64; 3], bool) {
        let [vx, vy, vz] = velocity;

        // Query window: the swept box, exactly as vanilla computes it. The `+ 1`
        // is not slack, it is part of the sweep: a box moving 0.2 into a wall still
        // needs the collider that is one block ahead, and a box falling fast needs
        // the floor it will reach. Clamping this to a smaller window made falls
        // pass through the ground and turned walking into a crawl, because the
        // ground clip never happened and `landed` stayed false.
        let sweep_x = vx.abs() + 1.0;
        let sweep_y = vy.abs() + 1.0;
        let sweep_z = vz.abs() + 1.0;

        let area = self.box_at(position).inflated(sweep_x, sweep_y, sweep_z);
        let mut boxes = std::mem::take(&mut self.buffer_vertical);
        self.collect(area, &mut boxes);
        let (position, clipped_y) = self.move_axis(position, velocity, 1, &boxes);
        self.buffer_vertical = boxes;
        let landed = vy < 0.0 && (clipped_y - vy).abs() > EPSILON;

        let area = self.box_at(position).inflated(sweep_x, 0.0, sweep_z);
        let mut boxes = std::mem::take(&mut self.buffer_horizontal);
        self.collect(area, &mut boxes);
        let (moved, dx) = self.move_axis(position, [vx, 0.0, vz], 0, &boxes);
        let (moved, dz) = self.move_axis(moved, [0.0, 0.0, vz], 2, &boxes);
        self.buffer_horizontal = boxes;

        let blocked_x = (dx - vx).abs() > EPSILON;
        let blocked_z = (dz - vz).abs() > EPSILON;
        if allow_step && (blocked_x || blocked_z) {
            // The move was cut short, so the player is walking into something. If
            // that something is a slab or a stair, vanilla lifts them onto it
            // instead of stopping; anything taller needs a jump.
            if let Some((raised, raised_velocity)) =
                self.try_step_up(position, [vx, 0.0, vz], (dx, dz), (sweep_x, sweep_z))
            {
                return (raised, raised_velocity, true);
            }
        }
        // Invariant: a tick may never end with the body deeper inside geometry
        // than it started. Vanilla gets this for free because its clip resolves
        // against the swept box and the box never begins inside anything; this
        // model also has step-up snaps and float dust from previous clips, and a
        // body that has drifted 0.08 into a fence is reported by `clip` as "not
        // wholly beyond the face" — so the collider is skipped and the player
        // walks through the fence, which is exactly what happened.
        //
        // The check only runs when something actually blocked the move: an
        // unclipped translation cannot end inside geometry that it started outside
        // of, and skipping the common case keeps A* affordable.
        if blocked_x || blocked_z {
            let ended = self.box_at(moved);
            if !self.free_box(ended) && self.free_box(self.box_at(position)) {
                return (position, [0.0, clipped_y, 0.0], landed);
            }
        }

        (moved, [dx, clipped_y, dz], landed)
    }

    /// Advance one tick.
    ///
    /// `input.jump` means "the jump key is held": on the ground it starts a jump,
    /// in liquid it swims upward for as long as it is held, which is what a
    /// player actually does to get out of water.
    pub fn tick(&mut self, position: [f64; 3], velocity: [f64; 3], input: TickInput) -> Tick {
        let [vx0, vy0, vz0] = velocity;
        let (ax, az) = input_vector(input.yaw, input.forward, input.strafe);
        let in_water = self.in_liquid(position);

        let mut vx = vx0;
        let mut vy = vy0;
        let mut vz = vz0;

        if input.flying {
            vx = (vx + ax * FLY_ACCELERATION) * FLY_DRAG;
            vz = (vz + az * FLY_ACCELERATION) * FLY_DRAG;
            vy = 0.0;
            let (moved, resolved, _) = self.move_box(position, [vx, vy, vz], false);
            return Tick {
                position: moved,
                velocity: resolved,
                on_ground: self.supported(moved),
                in_liquid: false,
            };
        }

        if in_water {
            vx += ax * SWIM_ACCELERATION;
            vz += az * SWIM_ACCELERATION;
            vy = vy - SWIM_GRAVITY + if input.jump { 0.06 } else { 0.0 };
            // Water drag is applied after the move, as in the reference.
            let (moved, resolved, landed) = self.move_box(position, [vx, vy, vz], false);
            return Tick {
                position: moved,
                velocity: [
                    resolved[0] * WATER_DRAG_XZ,
                    resolved[1] * WATER_DRAG_Y,
                    resolved[2] * WATER_DRAG_XZ,
                ],
                on_ground: landed || self.supported(moved),
                in_liquid: true,
            };
        }

        // Friction first, then acceleration. This ordering is what makes the
        // model reproduce the ground speeds that were measured on a live server:
        //
        //     v(n+1) = v(n) * f + a  =>  terminal = a / (1 - f)
        //     walking:  0.1  / 0.454 = 0.22 blocks/tick
        //     sprinting: 0.13 / 0.454 = 0.286 blocks/tick
        //
        // Adding the acceleration before the friction instead gives
        // `a * f / (1 - f) = 0.12`, which is exactly one extra friction factor
        // short of vanilla and would make every planned route twice as slow as
        // reality. Gravity keeps vanilla's own order, `(v - 0.08) * 0.98`, which
        // converges to the measured -3.92 blocks/tick terminal fall.
        let grounded = self.supported(position);
        let velocity = integrate([vx, vy, vz], ax, az, grounded, &input);
        let [vx, vy, vz] = velocity;

        let (moved, resolved, landed) = self.move_box(position, [vx, vy, vz], grounded);
        // `landed` is vanilla's own vertical-collision test. The second clause
        // covers standing still: gravity is clipped away every tick, so the box
        // never "lands" but is still on the ground. A jump is *not* on the
        // ground, which is why the check requires non-upward velocity.
        let on_ground = landed || (resolved[1] <= 0.0 && self.supported(moved));
        Tick {
            position: moved,
            velocity: resolved,
            on_ground,
            in_liquid: false,
        }
    }

    /// Drop the box onto the floor; used after a teleport or a spawn.
    pub fn settle(&mut self, position: [f64; 3], ticks: usize) -> ([f64; 3], bool) {
        let mut position = position;
        let mut velocity = [0.0, 0.0, 0.0];
        let mut on_ground = false;
        for _ in 0..ticks {
            let tick = self.tick(position, velocity, TickInput::default());
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            if on_ground {
                break;
            }
        }
        (position, on_ground)
    }
}
