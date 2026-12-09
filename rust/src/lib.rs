//! Rust-first runtime for a Minecraft Java Edition agent.
//!
//! The original Python package remains available as a behavioural oracle
//! while subsystems are migrated and checked against its captured vectors.

#![forbid(unsafe_code)]

pub mod client;
pub mod entity;
pub mod entity_runtime;
pub mod net;
pub mod player;
pub mod protocol;
pub mod recipe_runtime;
pub mod runtime;
pub mod session;
pub mod world;

/// Protocol used by the checked-in reference implementation.
pub const REFERENCE_PROTOCOL_VERSION: i32 = 767;
/// Minecraft Java Edition version corresponding to protocol 767.
pub const REFERENCE_GAME_VERSION: &str = "1.21.1";
