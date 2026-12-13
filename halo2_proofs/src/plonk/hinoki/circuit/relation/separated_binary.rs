//! Place the arithmetic witness in a prefix of the packed commitment.

use std::collections::BTreeSet;

use super::{Atom, Compiler, Fp, PrimeField, Slot, Value};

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

pub(in crate::plonk::hinoki) struct SeparatedBinary {
    addresses: Vec<u32>,
    pub arithmetic_bits: usize,
    pub projection_start: usize,
    pub end: usize,
    pub bindings: Vec<BinaryEquality>,
}

impl SeparatedBinary {
    pub fn address(&self, binary_slot: usize) -> usize {
        self.addresses[binary_slot] as usize
    }

    pub fn absorb(&self, hasher: &mut blake3::Hasher) {
        hasher.update(b"separated binary witness v1");
        let number = |h: &mut blake3::Hasher, n: usize| {
            h.update(&(n as u64).to_le_bytes());
        };
        number(hasher, self.arithmetic_bits);
        number(hasher, self.projection_start);
        number(hasher, self.end);
        number(hasher, self.addresses.len());
        for address in &self.addresses {
            hasher.update(&address.to_le_bytes());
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
            addresses: addresses[offset..].to_vec(),
            arithmetic_bits,
            projection_start,
            end,
            bindings,
        });
        Ok(())
    }
}
