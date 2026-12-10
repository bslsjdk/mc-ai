//! Agent-facing semantic tools for the Vanilla 1.21.1 client runtime.
//!
//! The agent layer owns orchestration, not protocol state. All inbound packets
//! still pass through one ordered ClientRuntime reader, while tools express
//! intent-level actions and navigation runs one movement tick at a time.

mod session;

pub use session::{AgentError, AgentSession, tool_definitions};
