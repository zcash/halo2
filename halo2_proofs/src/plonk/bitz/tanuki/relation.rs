//! Degree-two equations over base-field coefficients and bounded slots.

use super::super::{akita::field::Fq, circuit::relation::WordShape};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::plonk::bitz) struct Slot(pub(in crate::plonk::bitz) usize);

#[derive(Clone, Default)]
pub(in crate::plonk::bitz) struct Affine {
    pub(in crate::plonk::bitz) constant: Fq,
    pub(in crate::plonk::bitz) terms: Vec<(Slot, Fq)>,
}

impl Affine {
    pub(in crate::plonk::bitz) fn slot(slot: Slot) -> Self {
        Self {
            constant: Fq::ZERO,
            terms: vec![(slot, Fq::ONE)],
        }
    }

    fn absorb(&self, hash: &mut blake3::Hasher) {
        hash.update(&self.constant.to_bytes());
        hash.update(&(self.terms.len() as u64).to_le_bytes());
        for &(slot, coefficient) in &self.terms {
            hash.update(&(slot.0 as u64).to_le_bytes());
            hash.update(&coefficient.to_bytes());
        }
    }
}

#[derive(Default)]
pub(in crate::plonk::bitz) struct Equation {
    pub(in crate::plonk::bitz) linear: Affine,
    pub(in crate::plonk::bitz) products: Vec<[Affine; 2]>,
}

#[derive(Default)]
pub(in crate::plonk::bitz) struct Relation {
    pub(in crate::plonk::bitz) slots: Vec<WordShape>,
    pub(in crate::plonk::bitz) equations: Vec<Equation>,
    bits: usize,
}

impl Relation {
    pub(in crate::plonk::bitz) fn with_prefix(bits: usize) -> Self {
        Self {
            bits,
            ..Self::default()
        }
    }

    pub(in crate::plonk::bitz) fn view(&mut self, bit: usize, width: u8) -> Slot {
        assert!((1..u64::BITS as u8).contains(&width));
        assert!(bit + usize::from(width) <= self.bits);
        let slot = Slot(self.slots.len());
        self.slots.push(WordShape { bit, width });
        slot
    }

    pub(in crate::plonk::bitz) fn digest(&self) -> [u8; 32] {
        let mut hash = blake3::Hasher::new_derive_key("Halo2 Tanuki quadratic relation v1");
        hash.update(&(self.bits as u64).to_le_bytes());
        hash.update(&(self.slots.len() as u64).to_le_bytes());
        for slot in &self.slots {
            hash.update(&(slot.bit as u64).to_le_bytes());
            hash.update(&[slot.width]);
        }
        hash.update(&(self.equations.len() as u64).to_le_bytes());
        for equation in &self.equations {
            equation.linear.absorb(&mut hash);
            hash.update(&(equation.products.len() as u64).to_le_bytes());
            for [left, right] in &equation.products {
                left.absorb(&mut hash);
                right.absorb(&mut hash);
            }
        }
        *hash.finalize().as_bytes()
    }
}
