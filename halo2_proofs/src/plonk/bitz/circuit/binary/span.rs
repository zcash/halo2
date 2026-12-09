//! Compact ranges into an affine wire arena.

use std::ops::Range;

/// A wire range and the affine constant. Large ranges use a side table so the
/// ordinary record stays small even on platforms with 64-bit indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    start: u32,
    end_and_flags: u32,
}

impl Span {
    const CONSTANT: u32 = 1 << 31;
    const WIDE: u32 = 1 << 30;
    const INDEX_MASK: u32 = Self::WIDE - 1;

    pub(super) fn new(range: Range<usize>, constant: bool, wide: &mut Vec<Range<usize>>) -> Self {
        let flag = if constant { Self::CONSTANT } else { 0 };
        if range.end <= Self::INDEX_MASK as usize {
            Self {
                start: range.start as u32,
                end_and_flags: range.end as u32 | flag,
            }
        } else {
            // A vector of ranges has far fewer than 2^62 entries even on
            // 64-bit platforms. Use both words to encode the side table index.
            let index = wide.len() as u64;
            wide.push(range);
            Self {
                start: index as u32,
                end_and_flags: ((index >> u32::BITS) as u32) | Self::WIDE | flag,
            }
        }
    }

    pub(super) fn constant(self) -> bool {
        self.end_and_flags & Self::CONSTANT != 0
    }

    pub(super) fn range(self, wide: &[Range<usize>]) -> Range<usize> {
        let end = self.end_and_flags & Self::INDEX_MASK;
        if self.end_and_flags & Self::WIDE == 0 {
            self.start as usize..end as usize
        } else {
            let index = u64::from(self.start) | (u64::from(end) << u32::BITS);
            wide[index as usize].clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_ranges_and_constants_on_both_sides_of_the_inline_limit() {
        let mut wide = Vec::new();
        let limit = Span::INDEX_MASK as usize;
        for (range, constant) in [
            (0..0, false),
            (1..limit, true),
            (3..limit + 1, false),
            (limit + 2..limit + 5, true),
        ] {
            let span = Span::new(range.clone(), constant, &mut wide);
            assert_eq!(span.range(&wide), range);
            assert_eq!(span.constant(), constant);
        }
        assert_eq!(wide.len(), 2);
    }
}
