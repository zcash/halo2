//! Compact ranges into an affine wire arena.

use std::{num::NonZeroU32, ops::Range};

/// EXPERIMENT (prover memory): the kinds of wires of an affine form. The
/// kind tells what the one base of the form is (`Affine::base`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// No derived wire. The base is the base of the witness wires.
    Witness,
    /// No witness wire. The base is the base of the derived wires.
    Derived,
    /// Both kinds of wires. The base is the place of the two bases in a
    /// side table.
    Mixed,
}

/// Encode short spans inline and retain wide spans in a side table.
///
/// EXPERIMENT (prover memory): the span also holds the kind of the wires
/// of its form, in two bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span(NonZeroU32);

impl Span {
    const CONSTANT: u32 = 1 << 31;
    const WIDE: u32 = 1 << 30;
    const KIND_SHIFT: u32 = 28;
    const KIND_MASK: u32 = 0b11 << Self::KIND_SHIFT;
    const LENGTH_BITS: u32 = 5;
    const LENGTH_MASK: u32 = (1 << Self::LENGTH_BITS) - 1;
    /// The first value above each span index: the lowest bit of the kind.
    const INDEX_END: u32 = 1 << Self::KIND_SHIFT;
    // Leave room for the one-based inline encoding, which reserves zero.
    const INLINE_START: usize = ((Self::INDEX_END - 1) >> Self::LENGTH_BITS) as usize;

    pub(super) fn new(
        range: Range<usize>,
        constant: bool,
        kind: Kind,
        wide: &mut Vec<Range<usize>>,
    ) -> Result<Self, &'static str> {
        let flag = if constant { Self::CONSTANT } else { 0 };
        let kind = match kind {
            Kind::Witness => 0,
            Kind::Derived => 1,
            Kind::Mixed => 2,
        } << Self::KIND_SHIFT;
        let length = range.len();
        let packed = if range.start < Self::INLINE_START && length <= Self::LENGTH_MASK as usize {
            (((range.start as u32) << Self::LENGTH_BITS) | length as u32) + 1
        } else {
            let index = u32::try_from(wide.len()).map_err(|_| "too many wide affine spans")?;
            if index >= Self::INDEX_END {
                return Err("too many wide affine spans");
            }
            wide.push(range);
            index | Self::WIDE
        };
        Ok(Self(NonZeroU32::new(packed | flag | kind).unwrap()))
    }

    pub(super) fn constant(self) -> bool {
        self.0.get() & Self::CONSTANT != 0
    }

    #[inline(always)]
    pub(super) fn kind(self) -> Kind {
        match (self.0.get() & Self::KIND_MASK) >> Self::KIND_SHIFT {
            0 => Kind::Witness,
            1 => Kind::Derived,
            _ => Kind::Mixed,
        }
    }

    pub(super) fn range(self, wide: &[Range<usize>]) -> Range<usize> {
        let packed = self.0.get() & !(Self::CONSTANT | Self::KIND_MASK);
        if packed & Self::WIDE == 0 {
            let inline = packed - 1;
            let start = (inline >> Self::LENGTH_BITS) as usize;
            start..start + (inline & Self::LENGTH_MASK) as usize
        } else {
            wide[(packed & !Self::WIDE) as usize].clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_inline_and_wide_ranges_and_constants() {
        let mut wide = Vec::new();
        let limit = Span::INLINE_START;
        for (range, constant, kind) in [
            (0..0, false, Kind::Witness),
            (limit - 1..limit + 30, true, Kind::Mixed),
            (limit..limit + 1, false, Kind::Derived),
            (2..34, true, Kind::Witness),
            (limit - 1..limit + 30, false, Kind::Derived),
            (7..9, true, Kind::Mixed),
        ] {
            let span = Span::new(range.clone(), constant, kind, &mut wide).unwrap();
            assert_eq!(span.range(&wide), range);
            assert_eq!(span.constant(), constant);
            assert_eq!(span.kind(), kind);
        }
        assert_eq!(wide.len(), 2);
        assert_eq!(std::mem::size_of::<Option<Span>>(), 4);
    }
}
