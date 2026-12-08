//! Minecraft Java wire-protocol primitives.

mod buffer;
mod frame;

pub use buffer::{ProtocolError, Reader, Writer};
pub use frame::{encode_frame, FrameDecoder, DEFAULT_MAX_FRAME_LEN, DEFAULT_MAX_UNCOMPRESSED_LEN};
