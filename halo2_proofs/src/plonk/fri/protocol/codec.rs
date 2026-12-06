use super::{
    BatchCommitment, EvaluationClaim, Fp, OpeningProof, Reader, ReferenceKey, ReferenceProof, Sink,
};
use crate::plonk::fri::Commitment;

const PROOF_MAGIC: &[u8; 8] = b"H2FRIP01";
const DESCRIPTION_MAGIC: &[u8; 8] = b"H2FRID01";

impl ReferenceProof {
    /// Encode a masked proof in its canonical byte order.
    ///
    /// The trusted key supplies the column widths and the transcript supplies
    /// the evaluation points. Public inputs are supplied separately.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.put(PROOF_MAGIC);
        for batch in self.commitments.iter().flatten() {
            bytes.put(batch.root.as_bytes());
        }
        for claim in self.evaluations.iter().flatten() {
            bytes.put_field(&claim.value);
        }
        self.opening.encode_masked(&mut bytes);
        bytes
    }
}

impl ReferenceKey {
    /// Encode the constraint program and a fingerprint of the complete key.
    ///
    /// The fingerprint also binds the FRI profile, fixed columns, and copy
    /// permutation. This description can be pinned as a test fixture.
    pub fn circuit_description(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.put(DESCRIPTION_MAGIC);
        bytes.put(&self.digest());
        self.cs.encode(&mut bytes);
        bytes
    }

    /// Decode a masked proof under this key and the supplied public inputs.
    ///
    /// Rejects malformed encodings. Use [Self::verify] to check the proof.
    pub fn read_proof(&self, instances: &[Vec<Fp>], bytes: &[u8]) -> Option<ReferenceProof> {
        if !self.accepts_instances(instances) {
            return None;
        }
        let mut reader = Reader(bytes);
        if reader.take(PROOF_MAGIC.len())? != PROOF_MAGIC {
            return None;
        }

        let widths = self.proof_widths();
        let mut commitments = [None; 4];
        for (batch, width) in commitments.iter_mut().zip(widths) {
            if width != 0 {
                *batch = Some(BatchCommitment {
                    root: Commitment::from_bytes(reader.take(blake3::OUT_LEN)?.try_into().ok()?),
                    width,
                });
            }
        }

        let (_, point, _) = self.verification_transcript(instances, commitments);
        let points = self.opening_points(point)?;
        let evaluations = points
            .into_iter()
            .map(|points| {
                points
                    .into_iter()
                    .map(|point| {
                        Some(EvaluationClaim {
                            point,
                            value: reader.field()?,
                        })
                    })
                    .collect()
            })
            .collect::<Option<_>>()?;
        let opening = OpeningProof::read_masked(&mut reader, self.params, widths)?;
        reader.is_empty().then_some(ReferenceProof {
            commitments,
            evaluations,
            opening,
        })
    }
}
