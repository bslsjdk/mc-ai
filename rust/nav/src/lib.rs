//! Vanilla-shaped navigation for a Minecraft Java 1.21.1 agent.
//!
//! Five pieces, all deliberately independent of the protocol/runtime crates:
//!
//! * [`physics`] — the player box, gravity, drag, step-up and collision
//!   resolution, ported from the Python reference that was measured against a
//!   live server. The planner and the executor must share one movement model or
//!   the planned route is fiction.
//! * [`blocks`] — the pinned 1.21.1 catalogue compiled into a lookup table
//!   (solid, liquid, hazard, climbable, hardness) **plus the real per-state
//!   collision shapes**, so a slab is half a block and a fence is three posts.
//! * [`astar`] — A* whose edges are *simulated* with that physics. A move exists
//!   only if the simulation lands the player on a standable block.
//! * [`jump`] — searches the *real* input space for the keys that clear a jump.
//!   No named strategies: if a per-tick input sequence exists that lands the
//!   player on the target, it is found. This is what keeps "a player can do it"
//!   and "the bot can do it" the same set.
//! * [`exec`] — replays a planned path tick by tick, notices when the world
//!   disagrees, and reports "replan" instead of walking into a wall forever.
//! * [`pilot`] — the loop around the other two: plan, walk, notice, replan, and
//!   give up with a reason when the replan budget runs out.
//! * [`place`] — the same collision shapes answering a different question:
//!   may this block go into that cell, and does breaking it drop the player.
//! * [`survey`] — raw terrain observations for the caller that is deciding:
//!   holes, steps, liquids and hazards around the player's feet.
//! * [`scan`] — finding specific blocks in a bounded volume, with exact
//!   positions, nearest first: the eyes for a find→walk→mine→repeat loop.
//!
//! [`world`] defines the one thing the planner needs from the client: the block
//! state at a position, with `None` meaning "not loaded" rather than "air".
//!
//! Everything here fails closed. Unloaded terrain is not walkable, an
//! unverified move is not an edge, and a goal that is not a legal standing spot
//! is reported instead of silently accepted.

pub mod astar;
pub mod blocks;
pub mod bridge;
pub mod exec;
pub mod jump;
pub mod physics;
pub mod pilot;
pub mod place;
pub mod raycast;
pub mod scan;
pub mod survey;
pub mod world;

pub use astar::{
    Edge, MovePlan, NavOptions, Navigator, Node, Path, PathError, PathSearch, SearchProgress,
};
pub use blocks::{BlockInfo, BlockTable, ShapeBox};
pub use bridge::{BlockSource, Snapshot, SourceView};
pub use exec::{Executor, ExecutorConfig, MoveTick, Step};
pub use jump::{InputTick, JumpCache, JumpFailure, JumpSearchConfig, JumpSolution, search_jump};
pub use physics::{Physics, Tick, TickInput};
pub use pilot::{Pilot, PilotConfig, PilotError, PilotStats, PilotStep};
pub use place::{BreakCheck, Placement, Refusal, can_place, check_break, standing_still_valid};
pub use raycast::{
    OutlineBox, OutlineTable, RayFace, RaycastError, RaycastHit, RaycastOptions, UnsupportedOutline,
};
pub use scan::{
    Bounds, FoundBlock, ScanReport, closest, find, find_ranges, find_ranges_with_stats, find_states,
};
pub use survey::{Column, ColumnKind, pits, survey};
pub use world::{BlockView, GridWorld};
