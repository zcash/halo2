//! Replay the circuit reductions and verify the packed witness opening.

use pasta_curves::pallas::Base as Fp;

use super::{
    open_claim, opening_weights,
    reductions::{masked_pallas, sumcheck::check_work},
    HinokiKey, HinokiProof, TRANSCRIPT_TAG,
};
#[cfg(feature = "unstable-hinoki-fingerprint")]
use crate::plonk::hinoki::fingerprint::{capture, BitsClaim, PallasClaim, Stage};
#[cfg(feature = "unstable-hinoki-fingerprint")]
use ff::PrimeField;

impl HinokiKey {
    /// Verify all bridge constraints together with the masked witness opening.
    pub fn verify(&self, instance: &[&[Fp]], proof: &HinokiProof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &HinokiProof) -> Option<()> {
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::Instance);
        self.accepts_instance(instance).then_some(())?;
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::CircuitWork);
        let mut transcript = self.transcript(instance, proof.root, &proof.binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        check_work(&mut transcript, proof.nonce)?;
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::PallasReduction);
        let mut batch = self.batch(instance, &mut transcript);
        let bridge = masked_pallas::verify(
            self.pallas,
            &self.relation,
            &mut batch,
            &proof.pallas,
            &mut transcript,
        )?;
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::claim(|claims| {
            claims.pallas = Some(PallasClaim {
                announced: bridge.announced.to_repr(),
                weights: bridge.weights.iter().map(|w| w.to_repr()).collect(),
            })
        });
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::stage(Stage::BitSumcheck);
        let terminal = self.bits.verify(
            &batch.words,
            self.shape.log_bits(),
            &proof.bits,
            &mut transcript,
        )?;
        #[cfg(feature = "unstable-hinoki-fingerprint")]
        capture::claim(|claims| {
            claims.bits = Some(BitsClaim {
                point: terminal.point.iter().map(|x| x.to_bytes()).collect(),
                weight: terminal.weight.to_bytes(),
                value: terminal.value.to_bytes(),
                round_weights: terminal
                    .round_weights
                    .iter()
                    .map(|w| w.to_bytes())
                    .collect(),
                bridge_weights: terminal
                    .bridge_weights
                    .iter()
                    .map(|w| w.to_bytes())
                    .collect(),
            })
        });
        drop(batch);
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let opening = self.opening(proof.root, &proof.binding, context, None);
        let arithmetic = {
            let (rows, columns) = opening_weights(self, &terminal);
            let claim = open_claim(&proof.bits, &terminal, &bridge, &rows, &columns);
            opening.verify_reduction(self.opening, &claim, &proof.opening)?
        };
        // The binary projection needs only the reduced arithmetic claim.
        drop((bridge, terminal));
        opening.verify_opening(arithmetic, &proof.opening)
    }
}
