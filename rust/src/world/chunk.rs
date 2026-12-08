//! Vanilla 1.21.1 chunk-section palette decoding.
//!
//! A section carries a block count, a 4096-entry block-state PalettedContainer,
//! and a 64-entry biome PalettedContainer. Values are stored least-significant
//! bits first in non-spanning 64-bit words, exactly as PackedIntegerArray does.

use thiserror::Error;

use crate::protocol::{ProtocolError, Reader};

const BLOCK_VOLUME: usize = 16 * 16 * 16;
const BIOME_VOLUME: usize = 4 * 4 * 4;
const MAX_PALETTE_ENTRIES: usize = 1 << 16;
const MAX_PACKED_WORDS: usize = 1 << 16;
const MAX_SECTION_COUNT: usize = 1024;

/// Which vanilla PalettedContainer layout is being decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKind {
    BlockStates,
    Biomes,
}

impl PaletteKind {
    const fn size(self) -> usize {
        match self {
            Self::BlockStates => BLOCK_VOLUME,
            Self::Biomes => BIOME_VOLUME,
        }
    }

    const fn minimum_local_bits(self) -> u8 {
        match self {
            Self::BlockStates => 4,
            Self::Biomes => 1,
        }
    }

    const fn maximum_local_bits(self) -> u8 {
        match self {
            Self::BlockStates => 8,
            Self::Biomes => 3,
        }
    }
}

/// Malformed or excessive chunk palette data.
#[derive(Debug, Error)]
pub enum ChunkDecodeError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("invalid {kind:?} palette bit width {bits}")]
    InvalidBits { kind: PaletteKind, bits: u8 },
    #[error("palette entry count {actual} exceeds limit {limit}")]
    PaletteTooLarge { actual: usize, limit: usize },
    #[error("packed data word count {actual} does not match expected {expected}")]
    PackedLength { actual: usize, expected: usize },
    #[error("palette index {index} exceeds palette length {length}")]
    PaletteIndexOutOfRange { index: usize, length: usize },
    #[error("chunk section count {0} exceeds the configured limit")]
    SectionCountTooLarge(usize),
    #[error("negative or invalid VarInt {0}")]
    InvalidVarInt(i32),
    #[error("palette index {index} is outside container size {size}")]
    IndexOutOfBounds { index: usize, size: usize },
}

/// One decoded vanilla PalettedContainer.
///
/// A missing palette means the packed values are already global registry IDs.
/// A one-entry palette is represented explicitly for the zero-bit singleton
/// encoding, preserving the same lookup path as local palettes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteContainer {
    pub kind: PaletteKind,
    pub bits_per_entry: u8,
    pub palette: Option<Vec<i32>>,
    pub packed: Vec<u64>,
    pub size: usize,
}

impl PaletteContainer {
    pub fn decode(reader: &mut Reader<'_>, kind: PaletteKind) -> Result<Self, ChunkDecodeError> {
        let bits = reader.u8()?;
        let min_bits = kind.minimum_local_bits();
        let max_local_bits = kind.maximum_local_bits();

        if bits > 32 || (bits != 0 && bits < min_bits) {
            return Err(ChunkDecodeError::InvalidBits { kind, bits });
        }

        if bits == 0 {
            let value = reader.varint()?;
            if value < 0 {
                return Err(ChunkDecodeError::InvalidVarInt(value));
            }
            let word_count = read_non_negative_varint(reader)?;
            if word_count != 0 {
                return Err(ChunkDecodeError::PackedLength {
                    actual: word_count,
                    expected: 0,
                });
            }
            return Ok(Self {
                kind,
                bits_per_entry: 0,
                palette: Some(vec![value]),
                packed: Vec::new(),
                size: kind.size(),
            });
        }

        let local = bits <= max_local_bits;
        let palette = if local {
            let count = read_non_negative_varint(reader)?;
            if count == 0 || count > MAX_PALETTE_ENTRIES || count > (1_usize << bits) {
                return Err(ChunkDecodeError::PaletteTooLarge {
                    actual: count,
                    limit: MAX_PALETTE_ENTRIES.min(1_usize << bits),
                });
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let id = reader.varint()?;
                if id < 0 {
                    return Err(ChunkDecodeError::InvalidVarInt(id));
                }
                entries.push(id);
            }
            Some(entries)
        } else {
            None
        };

        let word_count = read_non_negative_varint(reader)?;
        let entries_per_word = 64 / usize::from(bits);
        let expected = kind.size().div_ceil(entries_per_word);
        if word_count > MAX_PACKED_WORDS || word_count != expected {
            return Err(ChunkDecodeError::PackedLength {
                actual: word_count,
                expected,
            });
        }
        let mut packed = Vec::with_capacity(word_count);
        for _ in 0..word_count {
            packed.push(reader.u64()?);
        }

        Ok(Self {
            kind,
            bits_per_entry: bits,
            palette,
            packed,
            size: kind.size(),
        })
    }

    /// Read a local index or global registry ID at a linear container index.
    pub fn get_index(&self, index: usize) -> Result<i32, ChunkDecodeError> {
        if index >= self.size {
            return Err(ChunkDecodeError::IndexOutOfBounds {
                index,
                size: self.size,
            });
        }
        if self.bits_per_entry == 0 {
            return Ok(self.palette.as_ref().expect("zero-bit palette")[0]);
        }

        let bits = usize::from(self.bits_per_entry);
        let entries_per_word = 64 / bits;
        let word = self.packed[index / entries_per_word];
        let shift = (index % entries_per_word) * bits;
        let mask = (1_u64 << bits) - 1;
        let value = ((word >> shift) & mask) as usize;

        match &self.palette {
            Some(palette) => {
                palette
                    .get(value)
                    .copied()
                    .ok_or(ChunkDecodeError::PaletteIndexOutOfRange {
                        index: value,
                        length: palette.len(),
                    })
            }
            None => Ok(value as i32),
        }
    }

    pub fn get_block(&self, x: usize, y: usize, z: usize) -> Result<i32, ChunkDecodeError> {
        if self.kind != PaletteKind::BlockStates || x >= 16 || y >= 16 || z >= 16 {
            return Err(ChunkDecodeError::InvalidVarInt(-1));
        }
        let index = (y << 8) | (z << 4) | x;
        self.get_index(index)
    }

    pub fn get_biome(&self, x: usize, y: usize, z: usize) -> Result<i32, ChunkDecodeError> {
        if self.kind != PaletteKind::Biomes || x >= 4 || y >= 4 || z >= 4 {
            return Err(ChunkDecodeError::InvalidVarInt(-1));
        }
        let index = (y << 4) | (z << 2) | x;
        self.get_index(index)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSection {
    pub non_empty_block_count: i16,
    pub block_states: PaletteContainer,
    pub biomes: PaletteContainer,
}

impl ChunkSection {
    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, ChunkDecodeError> {
        let non_empty_block_count = reader.i16()?;
        let block_states = PaletteContainer::decode(reader, PaletteKind::BlockStates)?;
        let biomes = PaletteContainer::decode(reader, PaletteKind::Biomes)?;
        Ok(Self {
            non_empty_block_count,
            block_states,
            biomes,
        })
    }
}

pub fn decode_sections(
    reader: &mut Reader<'_>,
    section_count: usize,
) -> Result<Vec<ChunkSection>, ChunkDecodeError> {
    if section_count > MAX_SECTION_COUNT {
        return Err(ChunkDecodeError::SectionCountTooLarge(section_count));
    }
    let mut sections = Vec::with_capacity(section_count);
    for _ in 0..section_count {
        sections.push(ChunkSection::decode(reader)?);
    }
    Ok(sections)
}

fn read_non_negative_varint(reader: &mut Reader<'_>) -> Result<usize, ChunkDecodeError> {
    let raw = reader.varint()?;
    if raw < 0 {
        return Err(ChunkDecodeError::InvalidVarInt(raw));
    }
    Ok(raw as usize)
}

#[cfg(test)]
mod tests {
    use super::{ChunkSection, PaletteContainer, PaletteKind, decode_sections};
    use crate::protocol::{Reader, Writer};

    fn write_palette(writer: &mut Writer, bits: u8, palette: Option<&[i32]>, words: &[u64]) {
        writer.u8(bits);
        if let Some(entries) = palette {
            writer.varint(entries.len() as i32);
            for id in entries {
                writer.varint(*id);
            }
        } else if bits == 0 {
            unreachable!("singleton palette uses one raw ID");
        }
        writer.varint(words.len() as i32);
        for word in words {
            writer.u64(*word);
        }
    }

    #[test]
    fn decodes_block_and_biome_palettes_using_vanilla_index_order() {
        let mut writer = Writer::new();
        writer.i16(1);

        let mut block_words = vec![0_u64; 256];
        block_words[0] = 1;
        write_palette(&mut writer, 4, Some(&[0, 5]), &block_words);

        let biome_words = [0b10_u64];
        write_palette(&mut writer, 1, Some(&[2, 4]), &biome_words);

        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let section = ChunkSection::decode(&mut reader).unwrap();
        assert_eq!(section.non_empty_block_count, 1);
        assert_eq!(section.block_states.get_block(0, 0, 0).unwrap(), 5);
        assert_eq!(section.block_states.get_block(1, 0, 0).unwrap(), 0);
        assert_eq!(section.biomes.get_biome(0, 0, 0).unwrap(), 2);
        assert_eq!(section.biomes.get_biome(1, 0, 0).unwrap(), 4);
        assert!(reader.is_empty());
    }

    #[test]
    fn decodes_single_value_palette_without_storage_words() {
        let mut writer = Writer::new();
        writer.u8(0);
        writer.varint(1234);
        writer.varint(0);
        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let palette = PaletteContainer::decode(&mut reader, PaletteKind::BlockStates).unwrap();
        assert_eq!(palette.get_block(15, 15, 15).unwrap(), 1234);
        assert!(reader.is_empty());
    }

    #[test]
    fn decodes_global_palette_values_without_local_palette_table() {
        let mut writer = Writer::new();
        writer.u8(9);
        let mut words = vec![0_u64; 586];
        words[0] = 300 | (511_u64 << 9);
        writer.varint(words.len() as i32);
        for word in &words {
            writer.u64(*word);
        }
        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let palette = PaletteContainer::decode(&mut reader, PaletteKind::BlockStates).unwrap();
        assert!(palette.palette.is_none());
        assert_eq!(palette.get_block(0, 0, 0).unwrap(), 300);
        assert_eq!(palette.get_block(1, 0, 0).unwrap(), 511);
        assert!(reader.is_empty());
    }

    #[test]
    fn rejects_wrong_packed_word_count_and_invalid_palette_index() {
        let mut wrong_count = Writer::new();
        wrong_count.u8(4);
        wrong_count.varint(1);
        wrong_count.varint(0);
        wrong_count.varint(1);
        wrong_count.u64(0);
        let bytes = wrong_count.into_inner();
        let mut reader = Reader::new(&bytes);
        assert!(PaletteContainer::decode(&mut reader, PaletteKind::BlockStates).is_err());

        let mut bad_index = Writer::new();
        bad_index.u8(4);
        bad_index.varint(1);
        bad_index.varint(7);
        bad_index.varint(256);
        for _ in 0..256 {
            bad_index.u64(15);
        }
        let bytes = bad_index.into_inner();
        let mut reader = Reader::new(&bytes);
        let palette = PaletteContainer::decode(&mut reader, PaletteKind::BlockStates).unwrap();
        assert!(palette.get_block(0, 0, 0).is_err());
    }

    #[test]
    fn decodes_multiple_sections_in_sequence() {
        let mut writer = Writer::new();
        for _ in 0..2 {
            writer.i16(0);
            writer.u8(0);
            writer.varint(0);
            writer.varint(0); // empty long array
            writer.u8(0);
            writer.varint(1);
            writer.varint(0); // empty long array
        }
        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let sections = decode_sections(&mut reader, 2).unwrap();
        assert_eq!(sections.len(), 2);
        assert!(reader.is_empty());
    }
}
