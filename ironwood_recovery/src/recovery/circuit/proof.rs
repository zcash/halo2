//! The public input layout and FRI parameters for the recovery fixture.

use ff::{Field, PrimeField};
use halo2_proofs::{
    dev::MockProver,
    plonk::fri::{FriParameters, LookupArgument, ReferenceKey, ReferenceProof},
};

use super::{Fp, COMMITMENT_ROW, RK_ROW, ROW_LOG};

pub(super) struct RecoveryKey(ReferenceKey);

impl RecoveryKey {
    pub(super) fn from_fixture(fixture: &MockProver<Fp>) -> Option<Self> {
        let params = FriParameters::from_bounds((1 << ROW_LOG) + 512, ROW_LOG + 6, 37)?
            .with_query_grinding(20)?
            .with_folds(3)?;
        ReferenceKey::from_fixture(fixture, params, 256, 128, LookupArgument::LogDerivative)
            .map(Self)
    }

    pub(super) fn circuit_description(&self) -> Vec<u8> {
        self.0.circuit_description()
    }

    pub(super) fn prove_fixture(
        &self,
        fixture: &MockProver<Fp>,
        instances: &[Vec<Fp>],
    ) -> Option<ReferenceProof> {
        if !accepts_instances(instances) {
            return None;
        }
        self.0.prove_fixture(fixture, instances)
    }

    pub(super) fn read_proof(&self, instances: &[Vec<Fp>], bytes: &[u8]) -> Option<ReferenceProof> {
        if !accepts_instances(instances) {
            return None;
        }
        self.0.read_proof(instances, bytes)
    }

    pub(super) fn verify(&self, instances: &[Vec<Fp>], proof: &ReferenceProof) -> bool {
        accepts_instances(instances) && self.0.verify(instances, proof)
    }
}

fn accepts_instances(instances: &[Vec<Fp>]) -> bool {
    let [primary, digest, balance] = instances else {
        return false;
    };
    [primary.len(), digest.len(), balance.len()] == [COMMITMENT_ROW + 1, 2, 1]
        && (primary[RK_ROW] != Fp::ZERO || primary[RK_ROW + 1] != Fp::ZERO)
        && digest.iter().all(|word| {
            word.to_repr()[size_of::<u128>()..]
                .iter()
                .all(|&byte| byte == 0)
        })
}
