//! Minecraft Java wire-protocol primitives.

mod buffer;
mod frame;
pub mod schema;
pub mod codec;

pub use buffer::{ProtocolError, Reader, Writer};
pub use frame::{DEFAULT_MAX_FRAME_LEN, DEFAULT_MAX_UNCOMPRESSED_LEN, FrameDecoder, encode_frame};
