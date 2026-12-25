//! Build the Hinoki key from a Halo 2 circuit and its binary bindings.

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    hinoki::{
        circuit::{layouter::collect, relation::Relation},
        pcs::{BinaryMasks, Policy, Shape},
        BinaryCircuit, InstanceShape,
    },
    keygen::assembly::assemble,
    prover::witness::AdviceSelection,
    Circuit, ConstraintSystem,
};

use super::{
    reductions::{fp64_bit_sumcheck, masked_pallas, sumcheck::arity},
    HinokiKey, OpeningProfile,
};

impl HinokiKey {
    /// Compile a compact masked proof with hash-only columns outside the
    /// arithmetic opening. Keep the word additions in the arithmetic prefix
    /// and check hash bindings as bit equalities in the binary opening.
    /// Pass an empty binary circuit for a circuit with only Pallas constraints.
    pub fn from_circuit_with_separated_binary<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        binary: BinaryCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let rows = profile
            .row_log
            .and_then(|log| 1usize.checked_shl(log.try_into().ok()?))
            .ok_or("separated binary layout requires an explicit opening row log")?;
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let data = assemble(k, cs, config, circuit).map_err(debug_error)?;
        let relation = Relation::compile_binary(&data, instance_shape, binary, true, Some(rows))?;
        Self::from_relation(relation, domain, profile)
    }

    /// Compile a compact masked proof of `circuit`, with the columns that only
    /// the binary circuit reads outside the arithmetic opening.
    ///
    /// The circuit is synthesized without its floor planner: Hinoki gives a
    /// circuit no rows. The binary circuit is the one that the segments of the
    /// circuit build.
    pub fn from_circuit<C: Circuit<Fp>>(
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let rows = profile
            .row_log
            .and_then(|log| 1usize.checked_shl(log.try_into().ok()?))
            .ok_or("separated binary layout requires an explicit opening row log")?;
        Self::compile(circuit, domain, instance_shape, profile, true, Some(rows))
    }

    /// Compile a proof of `circuit`, substituting linear definitions of advice
    /// if `eliminate_linear_advice` is set, and with the binary circuit in
    /// columns of `separate_at` rows of its own if that is given.
    pub(super) fn compile<C: Circuit<Fp>>(
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        profile: OpeningProfile<'_>,
        eliminate_linear_advice: bool,
        separate_at: Option<usize>,
    ) -> Result<Self, String> {
        let mut cs = ConstraintSystem::default();
        let config = C::configure(&mut cs);
        let collected = collect(circuit, config).map_err(debug_error)?;
        let segments = collected.segments.clone();
        let assigned_advice = collected.advice_cells;
        let relation = Relation::compile_collected(
            &cs,
            collected,
            instance_shape,
            eliminate_linear_advice,
            separate_at,
        )?;
        Ok(Self {
            segments,
            assigned_advice,
            ..Self::from_relation(relation, domain, profile)?
        })
    }

    pub(super) fn from_relation(
        relation: Relation,
        domain: &'static [u8],
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let shape = Self::witness_shape(relation.bits, profile)?;
        let pallas = masked_pallas::Layout::new(&relation);
        let (bits, opening) = fp64_bit_sumcheck::Layout::with_opening(&relation, shape, pallas)?;
        let shape = opening.shape;
        let binary_arity =
            (relation.binary.bits != 0).then(|| arity(relation.binary.products.len()));
        let binary_masks = BinaryMasks::new(opening, binary_arity);
        let beep = Self::opening_policy(profile, shape, binary_masks.committed_words())?;
        if profile.final_log != 0 && beep.final_log() != profile.final_log {
            return Err("invalid BEEP final message length".into());
        }
        let digest = relation_digest(&relation);
        let advice_selection =
            AdviceSelection::new(relation.rows, relation.advice_len, relation.advice_cells());
        Ok(Self {
            relation,
            advice_selection,
            segments: vec![],
            assigned_advice: 0,
            domain,
            digest,
            shape,
            beep,
            binary_masks,
            pallas,
            bits,
            opening,
        })
    }

    fn witness_shape(bits: usize, profile: OpeningProfile<'_>) -> Result<Shape, &'static str> {
        let log = arity(bits).max(20);
        let log_rows = profile
            .row_log
            .unwrap_or_else(|| (log.div_ceil(2).max(16) + 2).min(log - 1));
        let log_columns = log
            .checked_sub(log_rows)
            .ok_or("row log exceeds witness arity")?;
        Shape::new(log_rows, log_columns).ok_or("invalid BitZ witness shape")
    }

    fn opening_policy(
        profile: OpeningProfile<'_>,
        shape: Shape,
        active_words: usize,
    ) -> Result<Policy, String> {
        let rates = profile
            .ladder
            .strip_prefix("beep-mask-pallas-compact:")
            .ok_or("fp64 requires the compact masked BEEP schedule")?;
        let (rates, slack_logs) = match rates.split_once('~') {
            Some((rates, logs)) => {
                let (first, second) = logs.split_once('-').ok_or("expected two Johnson slacks")?;
                (
                    rates,
                    Some([
                        first.parse().map_err(debug_error)?,
                        second.parse().map_err(debug_error)?,
                    ]),
                )
            }
            None => (rates, None),
        };
        let (first, second) = rates
            .split_once('-')
            .map_or((rates, None), |(first, second)| (first, Some(second)));
        let first: usize = first.parse().map_err(debug_error)?;
        let second = match second {
            Some(second) => second.parse().map_err(debug_error)?,
            None => first.checked_add(1).ok_or("invalid BEEP parameters")?,
        };
        Policy::new(
            shape.log_packed_len(),
            [first, second],
            profile.query_grinding,
            profile.recursive_k,
            active_words,
            slack_logs,
        )
        .ok_or_else(|| "invalid BEEP parameters".into())
    }
}

fn debug_error(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

pub(super) fn relation_digest(relation: &Relation) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key("zcash/halo2-bitz/native-pallas-key/v1");
    let mut h = crate::plonk::hinoki::transcript::BufferedHasher::new(&mut hasher);
    let number = |h: &mut crate::plonk::hinoki::transcript::BufferedHasher<'_>, x: usize| {
        h.update(&(x as u64).to_le_bytes());
    };
    for n in [
        relation.bits,
        relation.rows,
        relation.advice_len,
        relation.slots.len(),
        relation.equations.len(),
        relation.products.len(),
        relation.public.len(),
        relation.instance_columns,
    ] {
        number(&mut h, n);
    }
    for slot in &relation.slots {
        number(&mut h, slot.bit);
        number(&mut h, slot.width);
    }
    for equation in &relation.equations {
        h.update(relation.coefficient(equation.constant).to_repr().as_ref());
        number(&mut h, equation.linear.len());
        for (slot, coefficient) in relation.terms(&equation.linear) {
            h.update(&slot.to_le_bytes())
                .update(coefficient.to_repr().as_ref());
        }
    }
    if relation.factored {
        h.update(b"factored Pallas gates v1");
    }
    for term in &relation.products {
        number(&mut h, term.equation);
        if relation.factored {
            number(&mut h, term.factors.len());
        }
        for form in term.factors.forms() {
            number(&mut h, form.len());
            for (slot, coefficient) in relation.terms(form) {
                h.update(&slot.to_le_bytes())
                    .update(coefficient.to_repr().as_ref());
            }
        }
        h.update(
            relation
                .coefficient(term.factors.coefficient)
                .to_repr()
                .as_ref(),
        );
    }
    for &(equation, cell) in &relation.public {
        number(&mut h, equation);
        h.update(&cell.to_le_bytes());
    }
    if let Some(instance_shape) = &relation.instance_shape {
        instance_shape.bind(h.hasher());
    } else if relation.instance_columns != 0 {
        // The number of usable rows depends on the original queries, even
        // those eliminated when specializing an always-disabled gate.
        h.update(b"BitZ instance row limit v1");
        number(&mut h, relation.usable_rows_end);
    }
    if relation.binary.bits != 0 {
        h.update(b"binary circuit placement v1");
        number(&mut h, relation.binary_start);
        relation.binary.absorb(h.hasher());
        if let Some(placement) = &relation.separated_binary {
            placement.absorb(h.hasher());
        }
    }
    if !relation.bit_products.is_empty() {
        h.update(b"batched Pallas bit products v1");
        number(&mut h, relation.bit_products.len());
        for product in &relation.bit_products {
            number(&mut h, product.equation);
            for slot in [product.output, product.left, product.right] {
                h.update(&slot.to_le_bytes());
            }
        }
    }
    if !relation.selections.is_empty() {
        h.update(b"shared Pallas point selection v2");
        number(&mut h, relation.selections.len());
        for selection in &relation.selections {
            selection.absorb(h.hasher());
        }
    }
    drop(h);
    *hasher.finalize().as_bytes()
}
