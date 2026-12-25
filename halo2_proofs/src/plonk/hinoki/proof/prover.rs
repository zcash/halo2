//! Synthesize the circuit witness and construct a Hinoki proof.

use ff::Field;
use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    assigned::evaluate_columns_vartime,
    hinoki::{
        circuit::{layouter::witness, relation::Packed},
        pcs::{bitz::COLUMNS, CommittedWitness},
    },
    prover::witness::synthesize_selected_advice,
    Circuit, ConstraintSystem,
};

use super::{
    open_claim, opening_weights,
    reductions::{masked_pallas, sumcheck::grind},
    HinokiKey, HinokiProof, TRANSCRIPT_TAG,
};

impl HinokiKey {
    /// Synthesize `circuit` and prove it, for a key that
    /// [`Self::from_circuit`] made of the same circuit.
    pub fn prove_circuit<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<HinokiProof, String> {
        stage("fp64 synthesis start");
        if !self.accepts_instance(instance) {
            return Err("wrong instance or advice shape".into());
        }
        let config = C::configure(&mut ConstraintSystem::default());
        let witness = witness(
            circuit,
            config,
            instance,
            &self.relation.binary,
            &self.segments,
        )
        .map_err(|err| err.to_string())?;
        if witness.advice.len() != self.assigned_advice {
            return Err("the circuit is not the circuit of the key".into());
        }
        let [advice] = evaluate_columns_vartime(vec![witness.advice])
            .try_into()
            .expect("one column of advice");
        stage("fp64 synthesis");
        // A cell that the circuit does not assign has a free value.
        self.prove_witness(instance, &witness.inputs, |cell| {
            advice.get(cell).copied().unwrap_or(Fp::ZERO)
        })
    }

    /// Synthesize and prove using the masked fp64 path.
    pub fn prove_circuit_with_binary<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<HinokiProof, String> {
        stage("fp64 synthesis start");
        let advice = self.circuit_advice(circuit, instance)?;
        stage("fp64 synthesis");
        self.prove_witness(instance, inputs, |cell| {
            advice[self
                .advice_selection
                .rank(cell)
                .expect("compiled advice read")]
        })
    }

    fn prove_witness(
        &self,
        instance: &[&[Fp]],
        inputs: &[bool],
        advice: impl Fn(usize) -> Fp,
    ) -> Result<HinokiProof, String> {
        let (mut witness, values, operands) = self
            .relation
            .witness_from_advice(instance, inputs, advice)?;
        stage("fp64 witness");
        witness.words.resize((1 << self.shape.log_bits()) / 64, 0);
        let padding = self
            .opening
            .pad(&witness)
            .ok_or("could not allocate fp64 bridge pads")?;
        let commitment = CommittedWitness::new(&self.beep, &padding.witness, self.binary_masks)
            .ok_or("could not commit to the masked fp64 witness")?;
        let root = commitment.root();
        let binding = commitment.binding(&self.beep);
        stage("fp64 commit");
        let mut transcript = self.transcript(instance, root, &binding);
        transcript.absorb_slice(TRANSCRIPT_TAG);
        let nonce = grind(&mut transcript);
        let mut batch = self.batch(instance, &mut transcript);
        let (pallas, bridge) = masked_pallas::prove(
            self.pallas,
            &self.relation,
            &values,
            &mut batch,
            &padding.arithmetic,
            &mut transcript,
        )
        .ok_or("masked Pallas gate and lookup checks failed")?;
        drop(values);
        stage("fp64 Pallas reductions");
        let column_start = self.opening.column_start() / 64;
        let arithmetic_witness =
            (self.opening.active_columns() < self.shape.columns()).then(|| {
                let mut words = witness.words.clone();
                words[self.opening.active_columns() * self.shape.rows() / 64..].fill(0);
                Packed { words }
            });
        let (bits, terminal) = self
            .bits
            .prove(
                &batch.words,
                arithmetic_witness.as_ref().unwrap_or(&witness),
                &padding.witness.words[column_start..column_start + COLUMNS],
                &padding.rounds,
                &mut transcript,
            )
            .ok_or("masked fp64 bit sumcheck failed")?;
        drop(batch);
        drop(arithmetic_witness);
        stage("fp64 bit sumcheck");
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        let (rows, columns) = opening_weights(self, &terminal);
        let claim = open_claim(&bits, &terminal, &bridge, &rows, &columns);
        let opening = self
            .opening(root, &binding, context, Some(&operands))
            .prove(
                self.opening,
                &claim,
                &witness,
                &padding.witness,
                &commitment,
            )
            .ok_or("masked fp64 bridge or packed witness opening failed")?;
        stage("fp64 opening");
        Ok(HinokiProof {
            root,
            binding,
            nonce,
            pallas,
            bits,
            opening,
        })
    }

    fn circuit_advice<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
    ) -> Result<Vec<Fp>, String> {
        if !self.accepts_instance(instance) {
            return Err("wrong instance or advice shape".into());
        }
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let advice = synthesize_selected_advice(
            self.relation.rows.trailing_zeros(),
            circuit,
            instance,
            config,
            cs.constants,
            cs.num_advice_columns,
            self.relation.usable_rows_end,
            &self.advice_selection,
        )
        .map_err(|err| err.to_string())?;
        let [advice] = evaluate_columns_vartime(vec![advice])
            .try_into()
            .expect("one column of selected advice");
        Ok(advice)
    }
}

fn stage(name: &str) {
    if std::env::var_os("HALO2_FULL_BITZ_TRACE").is_some() {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("benchmark clock")
            .as_nanos();
        eprintln!("full_bitz completed {name} ns={ns}");
    }
}
