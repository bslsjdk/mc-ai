//! Incremental Minecraft packet framing with bounded decompression.
//!
//! Uncompressed frames are returned as `Bytes` slices from the receive buffer.
//! This avoids a per-packet payload copy; only zlib-compressed frames allocate
//! a new decompressed buffer.

use std::io::{Read, Write};

use bytes::{Buf, Bytes, BytesMut};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};

use super::{ProtocolError, Reader, Writer};

/// Default maximum on-wire frame body (16 MiB).
pub const DEFAULT_MAX_FRAME_LEN: usize = 16 * 1024 * 1024;
/// Default maximum inflated packet body (64 MiB).
pub const DEFAULT_MAX_UNCOMPRESSED_LEN: usize = 64 * 1024 * 1024;
/// Socket reads in the transport are capped at 64 KiB.
const MAX_FEED_CHUNK: usize = 64 * 1024;

/// Encodes packet-id-plus-body into a Minecraft length-prefixed frame.
pub fn encode_frame(
    payload: &[u8],
    compression_threshold: Option<usize>,
) -> Result<Bytes, ProtocolError> {
    let mut body = Writer::with_capacity(payload.len().saturating_add(5));

    if let Some(threshold) = compression_threshold {
        if payload.len() >= threshold {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(payload)?;
            let compressed = encoder.finish()?;
            body.varint(i32::try_from(payload.len()).map_err(|_| {
                ProtocolError::FrameTooLarge {
                    actual: payload.len(),
                    limit: i32::MAX as usize,
                }
            })?);
            body.write(&compressed);
        } else {
            body.varint(0);
            body.write(payload);
        }
    } else {
        body.write(payload);
    }

    let body = body.into_inner();
    let mut frame = Writer::with_capacity(body.len().saturating_add(5));
    frame.varint(
        i32::try_from(body.len()).map_err(|_| ProtocolError::FrameTooLarge {
            actual: body.len(),
            limit: i32::MAX as usize,
        })?,
    );
    frame.write(&body);
    Ok(Bytes::from(frame.into_inner()))
}

/// Incremental frame parser. It accepts arbitrary TCP fragmentation and
/// coalescing while enforcing both compressed and inflated size limits.
#[derive(Debug)]
pub struct FrameDecoder {
    buffer: BytesMut,
    compression_threshold: Option<usize>,
    max_frame_len: usize,
    max_uncompressed_len: usize,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_FRAME_LEN, DEFAULT_MAX_UNCOMPRESSED_LEN)
    }
}

impl FrameDecoder {
    pub fn new(max_frame_len: usize, max_uncompressed_len: usize) -> Self {
        Self {
            buffer: BytesMut::with_capacity(8 * 1024),
            compression_threshold: None,
            max_frame_len,
            max_uncompressed_len,
        }
    }

    #[inline]
    pub fn set_compression(&mut self, threshold: Option<usize>) {
        self.compression_threshold = threshold;
    }

    #[inline]
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// Append one network read. The normal socket read size is at most 64 KiB.
    ///
    /// Use `next_packet()` to decode one frame at a time. This is important
    /// during login: after the Set Compression packet is handled, the caller
    /// must update the threshold before decoding a following frame that may
    /// already be present in this same TCP read.
    pub fn push(&mut self, input: &[u8]) -> Result<(), ProtocolError> {
        if input.len() > MAX_FEED_CHUNK {
            return Err(ProtocolError::FrameTooLarge {
                actual: input.len(),
                limit: MAX_FEED_CHUNK,
            });
        }
        let hard_limit = self
            .max_frame_len
            .saturating_add(MAX_FEED_CHUNK)
            .saturating_add(5);
        if self.buffer.len().saturating_add(input.len()) > hard_limit {
            return Err(ProtocolError::FrameTooLarge {
                actual: self.buffer.len().saturating_add(input.len()),
                limit: hard_limit,
            });
        }
        self.buffer.extend_from_slice(input);
        Ok(())
    }

    /// Return the next complete packet, leaving incomplete data buffered.
    ///
    /// This method intentionally emits only one packet. A connection can
    /// inspect it and change compression/encryption state before the next call.
    pub fn next_packet(&mut self) -> Result<Option<Bytes>, ProtocolError> {
        let Some((frame_len, prefix_len)) = peek_varint(&self.buffer)? else {
            return Ok(None);
        };
        if frame_len <= 0 {
            return Err(ProtocolError::InvalidLength(frame_len));
        }
        let frame_len = frame_len as usize;
        if frame_len > self.max_frame_len {
            return Err(ProtocolError::FrameTooLarge {
                actual: frame_len,
                limit: self.max_frame_len,
            });
        }

        let total_len = prefix_len.saturating_add(frame_len);
        if self.buffer.len() < total_len {
            return Ok(None);
        }

        // split_to/freeze shares the allocation; no payload copy here.
        let mut complete = self.buffer.split_to(total_len);
        complete.advance(prefix_len);
        let framed_body = complete.freeze();
        self.unwrap_frame(framed_body).map(Some)
    }

    /// Convenience method for streams whose compression state cannot change
    /// between frames in this batch. Stateful login code should use push/next.
    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<Bytes>, ProtocolError> {
        let mut packets = Vec::new();
        self.feed_into(input, &mut packets)?;
        Ok(packets)
    }

    /// Reuses a caller-owned output vector to avoid allocating one per read.
    /// Like `feed`, this drains the entire batch under the current settings.
    pub fn feed_into(
        &mut self,
        input: &[u8],
        packets: &mut Vec<Bytes>,
    ) -> Result<usize, ProtocolError> {
        self.push(input)?;
        let initial_count = packets.len();
        while let Some(packet) = self.next_packet()? {
            packets.push(packet);
        }
        Ok(packets.len() - initial_count)
    }

    fn unwrap_frame(&self, framed_body: Bytes) -> Result<Bytes, ProtocolError> {
        let Some(threshold) = self.compression_threshold else {
            return Ok(framed_body);
        };

        let mut reader = Reader::new(&framed_body);
        let declared_len = reader.varint()?;
        let compressed_or_plain = &framed_body[reader.position()..];

        if declared_len == 0 {
            if compressed_or_plain.len() >= threshold {
                return Err(ProtocolError::CompressionThreshold {
                    detail: "uncompressed packet is at or above the negotiated threshold",
                });
            }
            // Bytes::slice shares the backing allocation after dropping the
            // inner length prefix; no payload copy or new byte buffer.
            return Ok(framed_body.slice(reader.position()..));
        }

        if declared_len < 0 {
            return Err(ProtocolError::InvalidLength(declared_len));
        }
        let expected = declared_len as usize;
        if expected < threshold {
            return Err(ProtocolError::CompressionThreshold {
                detail: "compressed packet is below the negotiated threshold",
            });
        }
        if expected > self.max_uncompressed_len {
            return Err(ProtocolError::FrameTooLarge {
                actual: expected,
                limit: self.max_uncompressed_len,
            });
        }

        let mut decoder = ZlibDecoder::new(compressed_or_plain);
        let mut output = Vec::with_capacity(expected.min(1024 * 1024));
        decoder
            .by_ref()
            .take((expected as u64).saturating_add(1))
            .read_to_end(&mut output)?;
        if output.len() != expected {
            return Err(ProtocolError::DecompressedLengthMismatch {
                expected,
                actual: output.len(),
            });
        }
        Ok(Bytes::from(output))
    }
}

/// Parse a signed Minecraft VarInt without treating an incomplete prefix as
/// malformed. The fifth byte may carry only the high four payload bits.
fn peek_varint(input: &[u8]) -> Result<Option<(i32, usize)>, ProtocolError> {
    let mut value = 0_u32;
    for index in 0..5 {
        let Some(&byte) = input.get(index) else {
            return Ok(None);
        };
        if index == 4 && (byte & 0xF0) != 0 {
            return Err(ProtocolError::VarIntOverflow);
        }
        value |= u32::from(byte & 0x7F) << (index * 7);
        if (byte & 0x80) == 0 {
            return Ok(Some((value as i32, index + 1)));
        }
    }
    Err(ProtocolError::VarIntTooLong)
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::{FrameDecoder, encode_frame};
    use crate::protocol::ProtocolError;

    #[test]
    fn decodes_fragmented_length_prefix_and_body() {
        let frame = encode_frame(&[0x01, 0xAA, 0xBB], None).unwrap();
        let mut decoder = FrameDecoder::default();

        assert!(decoder.feed(&frame[..1]).unwrap().is_empty());
        assert!(decoder.feed(&frame[1..2]).unwrap().is_empty());
        let packets = decoder.feed(&frame[2..]).unwrap();

        assert_eq!(packets, vec![Bytes::from_static(&[0x01, 0xAA, 0xBB])]);
        assert_eq!(decoder.buffered_len(), 0);
    }

    #[test]
    fn decodes_multiple_coalesced_frames() {
        let first = encode_frame(&[1, 2], None).unwrap();
        let second = encode_frame(&[3, 4, 5], None).unwrap();
        let mut batch = Vec::with_capacity(first.len() + second.len());
        batch.extend_from_slice(&first);
        batch.extend_from_slice(&second);

        let mut decoder = FrameDecoder::default();
        let packets = decoder.feed(&batch).unwrap();
        assert_eq!(packets.len(), 2);
        assert_eq!(&packets[0][..], &[1, 2]);
        assert_eq!(&packets[1][..], &[3, 4, 5]);
    }

    #[test]
    fn compression_can_change_between_frames_in_one_tcp_read() {
        // The first packet is the server's Set Compression control packet and
        // is uncompressed; the next frame already uses the new threshold.
        let set_compression = encode_frame(&[0x03, 0x22], None).unwrap();
        let login_success = encode_frame(&[0x02, 0x33, 0x44], Some(1)).unwrap();
        let mut read = Vec::with_capacity(set_compression.len() + login_success.len());
        read.extend_from_slice(&set_compression);
        read.extend_from_slice(&login_success);

        let mut decoder = FrameDecoder::default();
        decoder.push(&read).unwrap();
        assert_eq!(
            decoder.next_packet().unwrap(),
            Some(Bytes::from_static(&[0x03, 0x22]))
        );

        // The dispatch layer handles Set Compression before pulling again.
        decoder.set_compression(Some(1));
        assert_eq!(
            decoder.next_packet().unwrap(),
            Some(Bytes::from_static(&[0x02, 0x33, 0x44]))
        );
        assert_eq!(decoder.next_packet().unwrap(), None);
    }

    #[test]
    fn compression_round_trip_on_both_sides_of_threshold() {
        let payload = vec![0x5A; 4096];
        let encoded = encode_frame(&payload, Some(128)).unwrap();
        let mut decoder = FrameDecoder::default();
        decoder.set_compression(Some(128));
        let decoded = decoder.feed(&encoded).unwrap();
        assert_eq!(decoded, vec![Bytes::from(payload)]);

        let small = encode_frame(&[1, 2, 3], Some(128)).unwrap();
        let decoded_small = decoder.feed(&small).unwrap();
        assert_eq!(&decoded_small[0][..], &[1, 2, 3]);
    }

    #[test]
    fn rejects_oversized_declared_frame_before_waiting_for_body() {
        let mut decoder = FrameDecoder::new(32, 128);
        // 33 encoded as a one-byte VarInt, with no body supplied.
        let error = decoder.feed(&[33]).unwrap_err();
        assert!(matches!(error, ProtocolError::FrameTooLarge { .. }));
    }

    #[test]
    fn rejects_compression_threshold_violation() {
        // A frame produced without compression has its first payload byte
        // interpreted as the declared inflated size after compression is on.
        // This gives a deliberately malformed declared size below threshold.
        let malformed = encode_frame(&[1, 2, 3, 4], None).unwrap();
        let mut decoder = FrameDecoder::default();
        decoder.set_compression(Some(8));
        assert!(matches!(
            decoder.feed(&malformed),
            Err(ProtocolError::CompressionThreshold { .. })
        ));
    }

    #[test]
    fn enforces_default_resource_limits() {
        let decoder = FrameDecoder::default();
        assert_eq!(decoder.max_frame_len, 16 * 1024 * 1024);
        assert_eq!(decoder.max_uncompressed_len, 64 * 1024 * 1024);
        assert!(decoder.max_frame_len < decoder.max_uncompressed_len);
    }
}
