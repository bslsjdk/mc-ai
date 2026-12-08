//! Bounded readers and writers for Minecraft's big-endian wire primitives.

use thiserror::Error;

/// Errors produced while reading or writing protocol data.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error(
        "unexpected end of input: requested {requested} bytes at offset {position}, {remaining} remain"
    )]
    UnexpectedEof {
        requested: usize,
        position: usize,
        remaining: usize,
    },
    #[error("invalid reader position {position} for input length {length}")]
    InvalidPosition { position: usize, length: usize },
    #[error("VarInt exceeds five bytes")]
    VarIntTooLong,
    #[error("VarLong exceeds ten bytes")]
    VarLongTooLong,
    #[error("VarInt final byte contains bits outside the 32-bit range")]
    VarIntOverflow,
    #[error("VarLong final byte contains bits outside the 64-bit range")]
    VarLongOverflow,
    #[error("negative or invalid frame length {0}")]
    InvalidLength(i32),
    #[error("frame length {actual} exceeds configured limit {limit}")]
    FrameTooLarge { actual: usize, limit: usize },
    #[error("compression threshold mismatch: {detail}")]
    CompressionThreshold { detail: &'static str },
    #[error("decompressed packet length mismatch: expected {expected}, got {actual}")]
    DecompressedLengthMismatch { expected: usize, actual: usize },
    #[error("stream ended with an incomplete packet frame")]
    TruncatedFrame,
    #[error("I/O or zlib error: {0}")]
    Io(#[from] std::io::Error),
}

/// A zero-copy cursor over a packet body.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    pub fn with_position(data: &'a [u8], position: usize) -> Result<Self, ProtocolError> {
        if position > data.len() {
            return Err(ProtocolError::InvalidPosition {
                position,
                length: data.len(),
            });
        }
        Ok(Self { data, position })
    }

    #[inline]
    pub fn position(&self) -> usize {
        self.position
    }

    #[inline]
    pub fn remaining(&self) -> usize {
        self.data.len() - self.position
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    /// Returns a borrowed slice; no allocation or copy occurs.
    pub fn read(&mut self, length: usize) -> Result<&'a [u8], ProtocolError> {
        let end = self
            .position
            .checked_add(length)
            .ok_or(ProtocolError::UnexpectedEof {
                requested: length,
                position: self.position,
                remaining: self.remaining(),
            })?;
        if end > self.data.len() {
            return Err(ProtocolError::UnexpectedEof {
                requested: length,
                position: self.position,
                remaining: self.remaining(),
            });
        }
        let output = &self.data[self.position..end];
        self.position = end;
        Ok(output)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let output = &self.data[self.position..];
        self.position = self.data.len();
        output
    }

    #[inline]
    pub fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.read(1)?[0])
    }

    #[inline]
    pub fn i8(&mut self) -> Result<i8, ProtocolError> {
        Ok(self.u8()? as i8)
    }

    #[inline]
    pub fn u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_be_bytes(
            self.read(2)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn i16(&mut self) -> Result<i16, ProtocolError> {
        Ok(i16::from_be_bytes(
            self.read(2)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_be_bytes(
            self.read(4)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(i32::from_be_bytes(
            self.read(4)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_be_bytes(
            self.read(8)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn i64(&mut self) -> Result<i64, ProtocolError> {
        Ok(i64::from_be_bytes(
            self.read(8)?.try_into().expect("exact read"),
        ))
    }

    #[inline]
    pub fn f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_bits(self.u32()?))
    }

    #[inline]
    pub fn f64(&mut self) -> Result<f64, ProtocolError> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// Reads a Minecraft VarInt, preserving its signed two's-complement value.
    pub fn varint(&mut self) -> Result<i32, ProtocolError> {
        let mut value = 0_u32;
        for index in 0..5 {
            let byte = self.u8()?;
            if index == 4 && (byte & 0xF0) != 0 {
                return Err(ProtocolError::VarIntOverflow);
            }
            value |= u32::from(byte & 0x7F) << (index * 7);
            if (byte & 0x80) == 0 {
                return Ok(value as i32);
            }
        }
        Err(ProtocolError::VarIntTooLong)
    }

    /// Reads a Minecraft VarLong, preserving its signed two's-complement value.
    pub fn varlong(&mut self) -> Result<i64, ProtocolError> {
        let mut value = 0_u64;
        for index in 0..10 {
            let byte = self.u8()?;
            if index == 9 && (byte & 0xFE) != 0 {
                return Err(ProtocolError::VarLongOverflow);
            }
            value |= u64::from(byte & 0x7F) << (index * 7);
            if (byte & 0x80) == 0 {
                return Ok(value as i64);
            }
        }
        Err(ProtocolError::VarLongTooLong)
    }
}

/// Growable packet writer. Multi-byte values use network byte order.
#[derive(Debug, Clone, Default)]
pub struct Writer {
    data: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            data: Vec::with_capacity(capacity),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    #[inline]
    pub fn write(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
    }

    #[inline]
    pub fn into_inner(self) -> Vec<u8> {
        self.data
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    #[inline]
    pub fn u8(&mut self, value: u8) {
        self.data.push(value);
    }

    #[inline]
    pub fn i8(&mut self, value: i8) {
        self.data.push(value as u8);
    }

    #[inline]
    pub fn u16(&mut self, value: u16) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn i16(&mut self, value: i16) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn u32(&mut self, value: u32) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn i32(&mut self, value: i32) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn u64(&mut self, value: u64) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn i64(&mut self, value: i64) {
        self.write(&value.to_be_bytes());
    }

    #[inline]
    pub fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    #[inline]
    pub fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    /// Writes the low 32 bits; negative values therefore use five bytes.
    pub fn varint(&mut self, value: i32) {
        let mut remaining = value as u32;
        loop {
            if (remaining & !0x7F) == 0 {
                self.u8(remaining as u8);
                return;
            }
            self.u8(((remaining & 0x7F) as u8) | 0x80);
            remaining >>= 7;
        }
    }

    /// Writes the low 64 bits; negative values therefore use ten bytes.
    pub fn varlong(&mut self, value: i64) {
        let mut remaining = value as u64;
        loop {
            if (remaining & !0x7F) == 0 {
                self.u8(remaining as u8);
                return;
            }
            self.u8(((remaining & 0x7F) as u8) | 0x80);
            remaining >>= 7;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ProtocolError, Reader, Writer};

    #[test]
    fn fixed_width_values_are_big_endian() {
        let mut writer = Writer::new();
        writer.u16(0x1234);
        writer.i32(-2);
        writer.f32(1.5);

        let bytes = writer.into_inner();
        assert_eq!(&bytes[..2], &[0x12, 0x34]);

        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.u16().unwrap(), 0x1234);
        assert_eq!(reader.i32().unwrap(), -2);
        assert_eq!(reader.f32().unwrap(), 1.5);
        assert!(reader.is_empty());
    }

    #[test]
    fn varint_round_trips_boundaries_and_signed_values() {
        for value in [0, 1, 127, 128, 255, 2_097_151, i32::MAX, -1, i32::MIN] {
            let mut writer = Writer::new();
            writer.varint(value);
            let encoded = writer.into_inner();
            let mut reader = Reader::new(&encoded);
            assert_eq!(reader.varint().unwrap(), value, "value {value}");
            assert!(reader.is_empty());
            if value < 0 {
                assert_eq!(encoded.len(), 5);
            }
        }
    }

    #[test]
    fn varlong_round_trips_signed_boundaries() {
        for value in [0, 127, 128, i64::MAX, -1, i64::MIN] {
            let mut writer = Writer::new();
            writer.varlong(value);
            let encoded = writer.into_inner();
            let mut reader = Reader::new(&encoded);
            assert_eq!(reader.varlong().unwrap(), value);
            assert!(reader.is_empty());
            if value < 0 {
                assert_eq!(encoded.len(), 10);
            }
        }
    }

    #[test]
    fn rejects_truncated_and_overflowing_varints() {
        assert!(matches!(
            Reader::new(&[0x80]).varint(),
            Err(ProtocolError::UnexpectedEof { .. })
        ));
        assert!(matches!(
            Reader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0x10]).varint(),
            Err(ProtocolError::VarIntOverflow)
        ));
    }

    #[test]
    fn failed_read_does_not_advance_cursor() {
        let mut reader = Reader::new(&[1, 2, 3]);
        assert!(reader.read(4).is_err());
        assert_eq!(reader.position(), 0);
        assert_eq!(reader.read(2).unwrap(), &[1, 2]);
        assert_eq!(reader.rest(), &[3]);
        assert!(reader.is_empty());
    }
}
