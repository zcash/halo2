//! Fixed Akita arithmetic and transcript-sampled prime fingerprints.

pub(super) mod field;
pub(super) mod fingerprint;

pub(super) const LIMB_BITS: usize = 20;
pub(super) const LIMBS: usize = 255_usize.div_ceil(LIMB_BITS);
pub(super) const COLUMNS: usize = 2 * LIMBS - 1;
