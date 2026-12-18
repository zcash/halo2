//! Place the arithmetic witness in a prefix of the packed commitment.

use crate::plonk::hinoki::DigestInput;
use std::collections::BTreeSet;

use super::{word_from_bits, Atom, Compiler, Fp, Packed, PrimeField, Slot, Value, WordShape};

const ARITHMETIC: usize = 0;
const BOUND_CELL: usize = 1;
const WORD_ADDITION: usize = 2;
const BINARY_ONLY: usize = 3;
const REGIONS: usize = 4;

pub(in crate::plonk::hinoki) enum BoundBits {
    Cell(Slot),
    Constant([u8; 32]),
}

pub(in crate::plonk::hinoki) struct BinaryEquality {
    pub start: usize,
    pub width: usize,
    pub bits: BoundBits,
}

const ADDRESS_BLOCK: usize = u64::BITS as usize;

struct AddressBlock {
    word_additions: u64,
    starts: [u32; 2],
}

impl AddressBlock {
    fn runs(&self, mut remaining: usize) -> impl Iterator<Item = (usize, usize)> {
        let mut mask = self.word_additions;
        std::iter::from_fn(move || {
            if remaining == 0 {
                return None;
            }
            let lane = (mask & 1) as usize;
            let consecutive = if lane == 0 {
                mask.trailing_zeros()
            } else {
                mask.trailing_ones()
            };
            let len = (consecutive as usize).min(remaining);
            remaining -= len;
            mask = mask.checked_shr(len as u32).unwrap_or(0);
            Some((lane, len))
        })
    }

    fn pack(&self, bits: &[bool], packed: &mut Packed) -> Result<(), &'static str> {
        let width = bits.len();
        let mut word = word_from_bits(bits);
        let full = u64::MAX >> (ADDRESS_BLOCK - width);
        if self.word_additions == 0 || self.word_additions == full {
            let lane = usize::from(self.word_additions != 0);
            return packed.write(
                WordShape {
                    bit: self.starts[lane] as usize,
                    width: width as u8,
                },
                word,
            );
        }

        let mut lanes = [0; 2];
        let mut widths = [0; 2];
        for (lane, len) in self.runs(width) {
            let run = word & (u64::MAX >> (ADDRESS_BLOCK - len));
            lanes[lane] |= run << widths[lane];
            widths[lane] += len;
            // In a mixed block each run is shorter than a full word.
            word >>= len;
        }
        for (lane, value) in lanes.into_iter().enumerate() {
            packed.write(
                WordShape {
                    bit: self.starts[lane] as usize,
                    width: widths[lane] as u8,
                },
                value,
            )?;
        }
        Ok(())
    }
}

/// Binary slots are placed, in order, into either the word-addition region
/// or the binary-only region. Store the choices and both starts per block.
struct BinaryAddresses {
    blocks: Vec<AddressBlock>,
    len: usize,
}

impl BinaryAddresses {
    fn from_regions(regions: &[u8], word_start: usize, binary_start: usize) -> Self {
        let mut starts = [binary_start as u32, word_start as u32];
        let blocks = regions
            .chunks(ADDRESS_BLOCK)
            .map(|chunk| {
                let word_additions = chunk.iter().enumerate().fold(0, |mask, (i, &region)| {
                    debug_assert!(matches!(usize::from(region), WORD_ADDITION | BINARY_ONLY));
                    mask | (u64::from(usize::from(region) == WORD_ADDITION) << i)
                });
                let block = AddressBlock {
                    word_additions,
                    starts,
                };
                let words = word_additions.count_ones();
                starts[0] += chunk.len() as u32 - words;
                starts[1] += words;
                block
            })
            .collect();
        Self {
            blocks,
            len: regions.len(),
        }
    }

    fn runs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.blocks.iter().enumerate().flat_map(|(i, block)| {
            let len = (self.len - i * ADDRESS_BLOCK).min(ADDRESS_BLOCK);
            let mut next = block.starts;
            block.runs(len).map(move |(lane, len)| {
                let start = next[lane];
                next[lane] += len as u32;
                (start as usize, len)
            })
        })
    }

    fn address(&self, slot: usize) -> u32 {
        assert!(slot < self.len);
        let block = &self.blocks[slot / ADDRESS_BLOCK];
        let bit = slot % ADDRESS_BLOCK;
        let before = (block.word_additions & ((1 << bit) - 1)).count_ones();
        if block.word_additions & (1 << bit) == 0 {
            block.starts[0] + (bit as u32 - before)
        } else {
            block.starts[1] + before
        }
    }
}

pub(in crate::plonk::hinoki) struct SeparatedBinary {
    addresses: BinaryAddresses,
    pub arithmetic_bits: usize,
    pub projection_start: usize,
    pub end: usize,
    pub bindings: Vec<BinaryEquality>,
}

impl SeparatedBinary {
    pub fn address(&self, binary_slot: usize) -> usize {
        self.addresses.address(binary_slot) as usize
    }

    /// Contiguous packed address ranges in binary slot order.
    pub(in crate::plonk::hinoki) fn address_runs(
        &self,
    ) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.addresses.runs()
    }

    pub(super) fn pack_witness(
        &self,
        bits: &[bool],
        packed: &mut Packed,
    ) -> Result<(), &'static str> {
        assert_eq!(bits.len(), self.addresses.len);
        for (block, bits) in self.addresses.blocks.iter().zip(bits.chunks(ADDRESS_BLOCK)) {
            block.pack(bits, packed)?;
        }
        Ok(())
    }

    pub fn absorb<H: DigestInput>(&self, hasher: &mut H) {
        hasher.update(b"separated binary witness v1");
        let number = |h: &mut H, n: usize| {
            h.update(&(n as u64).to_le_bytes());
        };
        number(hasher, self.arithmetic_bits);
        number(hasher, self.projection_start);
        number(hasher, self.end);
        number(hasher, self.addresses.len);
        for slot in 0..self.addresses.len {
            hasher.update(&self.addresses.address(slot).to_le_bytes());
        }
        number(hasher, self.bindings.len());
        for binding in &self.bindings {
            number(hasher, binding.start);
            number(hasher, binding.width);
            match &binding.bits {
                BoundBits::Cell(slot) => {
                    hasher.update(&[0]);
                    number(hasher, slot.bit);
                    number(hasher, slot.width);
                }
                BoundBits::Constant(bits) => {
                    hasher.update(&[1]).update(bits);
                }
            }
        }
    }
}

impl Compiler {
    pub(super) fn bind_separated_binary(
        &mut self,
        bindings: Vec<(usize, usize, Atom)>,
        rows: usize,
    ) -> Result<(), &'static str> {
        let mut resolved = Vec::with_capacity(bindings.len());
        let mut canonical = BTreeSet::new();
        for (start, width, atom) in bindings {
            if start
                .checked_add(width)
                .is_none_or(|end| end > self.relation.binary.bits)
            {
                return Err("invalid binary binding interval");
            }
            let value = self.read(atom)?;
            if let Value::Var(var) = value {
                let slot = self.relation.slots[var as usize];
                if slot.width > width {
                    return Err("binary binding cell exceeds its width");
                }
                if slot.width == Fp::NUM_BITS as usize && canonical.insert(var) {
                    // A 255-bit cell must represent its Pallas value canonically.
                    self.canonical(value)?;
                }
            }
            resolved.push((start, width, value));
        }

        let offset = self.relation.bits;
        let bits = offset
            .checked_add(self.relation.binary.bits)
            .ok_or("binary witness too large")?;
        self.relation.bits = bits;
        self.bind_word_additions(offset)?;

        // Keep each word-addition interval contiguous. Binding cells occupy
        // the end of the original arithmetic region so the binary projection
        // can visit them without allocating rows for every Pallas column.
        let mut region = vec![ARITHMETIC as u8; bits];
        region[offset..].fill(BINARY_ONLY as u8);
        for slot in self.relation.slots.iter().filter(|slot| slot.bit >= offset) {
            region[slot.bit..slot.bit + slot.width].fill(WORD_ADDITION as u8);
        }
        for &(_, _, value) in &resolved {
            if let Value::Var(var) = value {
                let slot = self.relation.slots[var as usize];
                region[slot.bit..slot.bit + slot.width].fill(BOUND_CELL as u8);
            }
        }
        let mut counts = [0usize; REGIONS];
        for &class in &region {
            counts[usize::from(class)] += 1;
        }
        let projection_start = counts[ARITHMETIC];
        let binary_start = projection_start + counts[BOUND_CELL];
        let live_arithmetic = binary_start + counts[WORD_ADDITION];
        let arithmetic_bits = if counts[BINARY_ONLY] == 0 {
            live_arithmetic
        } else {
            live_arithmetic
                .checked_next_multiple_of(rows)
                .ok_or("arithmetic witness too large")?
        };
        let end = arithmetic_bits
            .checked_add(counts[BINARY_ONLY])
            .filter(|&end| u32::try_from(end).is_ok())
            .ok_or("binary witness too large")?;
        // The bound cells were allocated in the original Pallas prefix. The
        // remaining slots have only the two binary placement classes.
        let binary_addresses =
            BinaryAddresses::from_regions(&region[offset..], binary_start, arithmetic_bits);
        if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
            eprintln!(
                "separated binary witness arithmetic_bits={live_arithmetic} arithmetic_padding={} word_addition_bits={} binary_only_bits={}",
                arithmetic_bits - live_arithmetic,
                counts[WORD_ADDITION],
                counts[BINARY_ONLY],
            );
        }
        let mut next = [0, projection_start, binary_start, arithmetic_bits];
        let addresses: Vec<_> = region
            .into_iter()
            .map(|class| {
                let next = &mut next[usize::from(class)];
                let address = *next;
                *next += 1;
                address as u32
            })
            .collect();
        for slot in &mut self.relation.slots {
            if slot.width == 0 {
                continue;
            }
            let start = addresses[slot.bit] as usize;
            // Every bit must keep its offset. A slot that alternates between
            // two adjacent regions can keep its endpoints and swap the rest.
            let moved = addresses[slot.bit..slot.bit + slot.width]
                .iter()
                .enumerate()
                .any(|(offset, &address)| address as usize != start + offset);
            if moved {
                return Err("binary split would break a packed slot");
            }
            slot.bit = start;
        }
        // Cached bit views are keyed by their addresses before the move.
        self.views.clear();
        let bindings = resolved
            .into_iter()
            .map(|(start, width, value)| BinaryEquality {
                start,
                width,
                bits: match value {
                    Value::Constant(value) => BoundBits::Constant(value.to_repr()),
                    Value::Var(var) => BoundBits::Cell(self.relation.slots[var as usize]),
                },
            })
            .collect();
        self.relation.bits = end;
        self.relation.binary_start = binary_start;
        self.relation.separated_binary = Some(SeparatedBinary {
            addresses: binary_addresses,
            arithmetic_bits,
            projection_start,
            end,
            bindings,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_every_byte_in_little_endian_order() {
        for value in 0..=u8::MAX {
            let bits: [bool; 8] = std::array::from_fn(|i| value & (1 << i) != 0);
            assert_eq!(word_from_bits(&bits), u64::from(value));
        }
    }

    #[test]
    fn binary_addresses_preserve_dense_placement() {
        let mut regions = vec![BINARY_ONLY as u8; ADDRESS_BLOCK];
        regions.extend([WORD_ADDITION as u8; ADDRESS_BLOCK]);
        regions.extend((0..ADDRESS_BLOCK + 5).map(|i| {
            if i % 3 == 0 {
                WORD_ADDITION as u8
            } else {
                BINARY_ONLY as u8
            }
        }));
        let map = BinaryAddresses::from_regions(&regions, 123, 1024);
        let addresses = map.runs().flat_map(|(start, len)| start..start + len);
        assert!(addresses.eq((0..regions.len()).map(|slot| map.address(slot) as usize)));
        let bits: Vec<_> = (0..regions.len()).map(|i| i % 5 < 2).collect();
        let mut packed = Packed::new(2048);
        for (block, bits) in map.blocks.iter().zip(bits.chunks(ADDRESS_BLOCK)) {
            block.pack(bits, &mut packed).unwrap();
        }
        let mut next = [1024, 123];
        for (slot, &region) in regions.iter().enumerate() {
            assert_eq!(packed.bit(map.address(slot) as usize), bits[slot]);
            let lane = usize::from(usize::from(region) == WORD_ADDITION);
            assert_eq!(map.address(slot), next[lane]);
            next[lane] += 1;
        }
    }
}
