//! Minecraft Java wire-protocol primitives.

mod buffer;
pub mod codec;
mod frame;
pub mod nbt;
pub mod schema;

pub use buffer::{ProtocolError, Reader, Writer};
pub use frame::{DEFAULT_MAX_FRAME_LEN, DEFAULT_MAX_UNCOMPRESSED_LEN, FrameDecoder, encode_frame};
