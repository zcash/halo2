//! Encoding of the batched FRI opening proof and its Merkle paths.

use super::{
    Digest, FoldOpening, FriParameters, MerkleOpening, OpeningProof, Openings, ARITY, FOLD_LOG,
};
use crate::{
    plonk::fri::constraints::{Reader, Sink, FIELD_BYTES},
    plonk::fri::{OpenedLeaf, SALT_BYTES},
};

impl OpeningProof {
    pub(crate) fn encode_masked(&self, bytes: &mut Vec<u8>) {
        for layer in &self.openings.layers {
            bytes.put(&layer.root);
        }
        for coefficient in &self.final_polynomial {
            bytes.put_field(coefficient);
        }
        if let Some(nonce) = self.query_nonce {
            bytes.put(&nonce.to_le_bytes());
        }
        for table in &self.openings.tables {
            table.encode(bytes, true);
        }
        for layer in &self.openings.layers {
            layer.opening.encode(bytes, false);
        }
    }

    pub(crate) fn read_masked(
        reader: &mut Reader<'_>,
        params: FriParameters,
        widths: [usize; 4],
    ) -> Option<Self> {
        let roots = (0..params.fold_rounds)
            .map(|_| -> Option<Digest> { reader.take(blake3::OUT_LEN)?.try_into().ok() })
            .collect::<Option<Vec<_>>>()?;
        let final_polynomial = (0..params.final_len())
            .map(|_| reader.field())
            .collect::<Option<_>>()?;
        let query_nonce = if params.query_grinding_bits == 0 {
            None
        } else {
            Some(u64::from_le_bytes(
                reader.take(size_of::<u64>())?.try_into().ok()?,
            ))
        };
        let tables = widths
            .into_iter()
            .filter(|width| *width != 0)
            .map(|width| {
                MerkleOpening::read(reader, params.queries(), params.domain_log, Some(width))
            })
            .collect::<Option<_>>()?;
        let layers = roots
            .into_iter()
            .enumerate()
            .map(|(index, root)| {
                let depth = params
                    .domain_log
                    .checked_sub(FOLD_LOG * (index as u32 + 1))?;
                let opening = MerkleOpening::read(reader, params.queries(), depth, None)?;
                Some(FoldOpening { root, opening })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            final_polynomial,
            query_nonce,
            openings: Openings { tables, layers },
        })
    }
}

impl MerkleOpening {
    fn encode(&self, bytes: &mut Vec<u8>, salted: bool) {
        bytes.put_u32(self.leaves.len());
        for leaf in &self.leaves {
            if salted {
                bytes.put(leaf.salt.as_ref().expect("masked table leaves have salts"));
            } else {
                bytes.put(&[u8::try_from(leaf.values.len()).expect("length of a fold opening")]);
            }
            for value in &leaf.values {
                bytes.put_field(value);
            }
        }
        bytes.put_u32(self.siblings.len());
        for hash in &self.siblings {
            bytes.put(hash);
        }
    }

    fn read(
        reader: &mut Reader<'_>,
        queries: usize,
        depth: u32,
        width: Option<usize>,
    ) -> Option<Self> {
        let min_leaf_bytes = match width {
            Some(width) => width.checked_mul(FIELD_BYTES)?.checked_add(SALT_BYTES)?,
            None => 1,
        };
        let leaf_count = reader.count(min_leaf_bytes)?;
        if leaf_count == 0 || leaf_count > queries {
            return None;
        }
        let mut leaves = Vec::with_capacity(leaf_count);
        for _ in 0..leaf_count {
            let (count, salt) = if let Some(width) = width {
                (width, Some(reader.take(SALT_BYTES)?.try_into().ok()?))
            } else {
                let count = usize::from(reader.u8()?);
                if count >= ARITY {
                    return None;
                }
                (count, None)
            };
            let values = (0..count).map(|_| reader.field()).collect::<Option<_>>()?;
            leaves.push(OpenedLeaf { values, salt });
        }
        let sibling_count = reader.count(blake3::OUT_LEN)?;
        if sibling_count > leaf_count.checked_mul(depth as usize)? {
            return None;
        }
        let siblings = (0..sibling_count)
            .map(|_| -> Option<Digest> { reader.take(blake3::OUT_LEN)?.try_into().ok() })
            .collect::<Option<_>>()?;
        Some(Self { leaves, siblings })
    }
}
