//! Vanilla-shaped navigation for a Minecraft Java 1.21.1 agent.
//!
//! Two pieces, both deliberately independent of the protocol/runtime crates:
//!
//! * [`physics`] — the player box, gravity, drag, step-up and collision
//!   resolution, ported from the Python reference that was measured against a
//!   live server. The planner and the executor must share one movement model or
//!   the planned route is fiction.
//! * [`astar`] — A* whose edges are *simulated* with that physics. A move exists
//!   only if the simulation lands the player on a standable block.
//!
//! [`blocks`] compiles the pinned block catalogue into a lookup table (solid,
//! liquid, hazard, climbable, hardness) and [`world`] defines the one thing the
//! planner needs from the client: the block state at a position, with `None`
//! meaning "not loaded" rather than "air".
//!
//! Everything here fails closed. Unloaded terrain is not walkable, an
//! unverified move is not an edge, and a goal that is not a legal standing spot
//! is reported instead of silently accepted.

pub mod astar;
pub mod blocks;
pub mod physics;
pub mod world;

pub use astar::{Edge, NavOptions, Navigator, Node, Path, PathError};
pub use blocks::{BlockInfo, BlockTable};
pub use physics::{Physics, Tick, TickInput};
pub use world::{BlockView, GridWorld};
