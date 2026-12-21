//! Compact ranges into an affine wire arena.

use std::{num::NonZeroU32, ops::Range};

/// Encode short spans inline and retain wide spans in a side table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span(NonZeroU32);

impl Span {
    const CONSTANT: u32 = 1 << 31;
    const WIDE: u32 = 1 << 30;
    const LENGTH_BITS: u32 = 5;
    const LENGTH_MASK: u32 = (1 << Self::LENGTH_BITS) - 1;
    // Leave room for the one-based inline encoding, which reserves zero.
    const INLINE_START: usize = ((Self::WIDE - 1) >> Self::LENGTH_BITS) as usize;

    pub(super) fn new(
        range: Range<usize>,
        constant: bool,
        wide: &mut Vec<Range<usize>>,
    ) -> Result<Self, &'static str> {
        let flag = if constant { Self::CONSTANT } else { 0 };
        let length = range.len();
        let packed = if range.start < Self::INLINE_START && length <= Self::LENGTH_MASK as usize {
            (((range.start as u32) << Self::LENGTH_BITS) | length as u32) + 1
        } else {
            let index = u32::try_from(wide.len()).map_err(|_| "too many wide affine spans")?;
            if index >= Self::WIDE {
                return Err("too many wide affine spans");
            }
            wide.push(range);
            index | Self::WIDE
        };
        Ok(Self(NonZeroU32::new(packed | flag).unwrap()))
    }

    pub(super) fn constant(self) -> bool {
        self.0.get() & Self::CONSTANT != 0
    }

    pub(super) fn with_constant(self, constant: bool) -> Self {
        let flag = if constant { Self::CONSTANT } else { 0 };
        Self(NonZeroU32::new((self.0.get() & !Self::CONSTANT) | flag).unwrap())
    }

    pub(super) fn range(self, wide: &[Range<usize>]) -> Range<usize> {
        let packed = self.0.get() & !Self::CONSTANT;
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
        for (range, constant) in [
            (0..0, false),
            (limit - 1..limit + 30, true),
            (limit..limit + 1, false),
            (2..34, true),
        ] {
            let span = Span::new(range.clone(), constant, &mut wide).unwrap();
            assert_eq!(span.range(&wide), range);
            assert_eq!(span.constant(), constant);
        }
        assert_eq!(wide.len(), 2);
        assert_eq!(std::mem::size_of::<Option<Span>>(), 4);
    }
}
