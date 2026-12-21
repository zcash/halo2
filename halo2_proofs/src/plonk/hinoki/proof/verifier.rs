//! Replay the circuit reductions and verify the packed witness opening.

use pasta_curves::pallas::Base as Fp;

use super::{
    open_claim, opening_weights,
    reductions::{masked_pallas, sumcheck::check_work},
    HinokiKey, HinokiProof, TRANSCRIPT_TAG,
};

impl HinokiKey {
    /// Verify all bridge constraints together with the masked witness opening.
    pub fn verify(&self, instance: &[&[Fp]], proof: &HinokiProof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: &HinokiProof) -> Option<()> {
        self.accepts_instance(instance).then_some(())?;
        let mut transcript = self.transcript(instance, proof.root, &proof.binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        check_work(&mut transcript, proof.nonce)?;
        let mut batch = self.batch(instance, &mut transcript);
        let bridge = masked_pallas::verify(
            self.pallas,
            &self.relation,
            &mut batch,
            &proof.pallas,
            &mut transcript,
        )?;
        let terminal = self.bits.verify(
            &batch.words,
            self.shape.log_bits(),
            &proof.bits,
            &mut transcript,
        )?;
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
