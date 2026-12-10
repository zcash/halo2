//! An experimental masked Tanuki prover for the Halo 2 circuit frontend.

mod bridge;
mod field;
mod gates;
mod lifted;
mod masked;
mod native;
mod pads;
mod prime;

use std::fmt;

use num_bigint::{BigInt, Sign};
use pasta_curves::pallas::Base as Fp;

use crate::plonk::{
    bitz::{
        akita::field::Fq2,
        circuit::relation::Packed,
        pcs::{
            akita, BinaryMasks, Binding, CommittedWitness, Opening, PairedProof, Policy, Root,
            Shape,
        },
        tanuki::relation::Relation,
        transcript::Blake3Transcript,
        InstanceShape, TanukiWordCircuit,
    },
    Circuit,
};

use super::{
    codec::{read_stream, take, write_stream},
    stage,
    sumcheck::{check_work, eq_table, grind},
    Key, OpeningProfile,
};
use bridge::{PROJECTIONS, TOTAL_COLUMNS};
use field::{Akita, Projected};
use lifted::{residue, Lifted};
use masked::{Exchange, Layout, Wire};
use native::Native;
use pads::Pads;
use prime::Prime;

/// A compact Tanuki circuit compiled from a Halo 2 frontend.
pub struct TanukiKey {
    frontend: Key,
    word: Option<TanukiWordCircuit>,
    native: Native,
    lifted: Lifted,
    native_masks: Layout,
    projection_masks: Layout,
    pads: Pads,
    bits: bridge::Layout,
    opening: akita::Layout,
    digest: [u8; 32],
    geometric_words: Vec<(usize, usize)>,
}

impl fmt::Debug for TanukiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TanukiKey")
            .field("packed_words", &self.packed_words())
            .finish_non_exhaustive()
    }
}

/// A masked Tanuki proof with a shared BitZ and BEEP opening.
pub struct TanukiProof {
    root: Root,
    binding: Binding,
    nonce: u64,
    arithmetic: Vec<u8>,
    bits: bridge::Proof,
    opening: PairedProof,
}

impl fmt::Debug for TanukiProof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TanukiProof")
            .field("root", &self.root.0)
            .finish_non_exhaustive()
    }
}

impl TanukiKey {
    /// Compile all hash operations over Akita and project the Pasta equations into fresh primes.
    pub fn from_circuit<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        mut word: TanukiWordCircuit,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let frontend = Key::from_circuit_with_linear_advice_elimination(
            k,
            circuit,
            domain,
            instance_shape,
            word.take_bindings(),
            profile,
        )?;
        Self::new(frontend, Some(word), profile)
    }

    /// Compile the same statements with additional polynomial advice substitution.
    pub fn from_circuit_with_compact_advice<C: Circuit<Fp>>(
        k: u32,
        circuit: &C,
        domain: &'static [u8],
        instance_shape: Option<InstanceShape>,
        mut word: TanukiWordCircuit,
        max_degree: usize,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let frontend = Key::from_circuit_with_compact_advice(
            k,
            circuit,
            domain,
            instance_shape,
            word.take_bindings(),
            max_degree.min(gates::MAX_DEGREE),
            profile,
        )?;
        Self::new(frontend, Some(word), profile)
    }

    /// Retain delegated binary XORs and use Akita and fresh primes for the other checks.
    pub fn from_binary_frontend(
        frontend: Key,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        Self::new(frontend, None, profile)
    }

    fn new(
        mut frontend: Key,
        word: Option<TanukiWordCircuit>,
        profile: OpeningProfile<'_>,
    ) -> Result<Self, String> {
        let relation = &frontend.relation;
        let mut hash = Relation::with_prefix(relation.bits);
        if let Some(word) = &word {
            word.constrain(&mut hash, relation.binary_start);
        }
        let digest = hash.digest();
        let (native, exact) = Native::compile(hash, relation);
        let lifted = Lifted::compile(relation, &exact)?;
        let native_masks = native.requirements();
        let projection_masks = gates::requirements(&lifted.groups);
        let pads = Pads::new(
            relation.bits,
            lifted.quotient_bits,
            projection_masks,
            native_masks,
        );
        let mut words = Vec::new();
        let geometric_words: Vec<_> = relation
            .slots
            .iter()
            .map(|slot| {
                let start = words.len();
                words.extend(slot.words());
                (start, words.len() - start)
            })
            .collect();
        words.extend_from_slice(pads.bind_layout());
        let native_slots: Vec<_> = native
            .slots
            .iter()
            .copied()
            .chain(pads.native_layout())
            .collect();
        let mut log = gates::arity(pads.data_bits()).max(20);
        let binary_arity = (word.is_none() && relation.binary.bits != 0)
            .then(|| gates::arity(relation.binary.products.len()));
        let rates = profile
            .ladder
            .strip_prefix("beep-mask-pallas-compact:")
            .and_then(|rates| rates.split_once('-'))
            .ok_or("Tanuki requires the compact masked BEEP profile")?;
        let rates = [
            rates
                .0
                .parse::<usize>()
                .map_err(|_| "invalid BEEP first rate")?,
            rates
                .1
                .parse::<usize>()
                .map_err(|_| "invalid BEEP second rate")?,
        ];
        let (shape, opening, masks, policy, bits) = loop {
            let rows = profile.row_log.unwrap_or(16);
            let shape = Shape::new(
                rows,
                log.checked_sub(rows).ok_or("invalid Tanuki row size")?,
            )
            .ok_or("Tanuki witness exceeds the BEEP domain")?;
            let bits = bridge::Layout::new(&words, native_slots.clone(), pads.data_bits(), log)
                .ok_or("Tanuki integer digit bounds")?;
            if let Some(opening) = akita::Layout::tanuki(
                shape,
                pads.data_bits(),
                bits.column_bits,
                TOTAL_COLUMNS,
                PROJECTIONS,
            ) {
                let masks = BinaryMasks::new(pads.data_bits(), shape, true, binary_arity)
                    .with_akita(opening);
                if let Some(policy) = Policy::new_compact(
                    shape.log_packed_len(),
                    rates,
                    profile.query_grinding,
                    profile.recursive_k,
                    masks.committed_words(),
                ) {
                    break (shape, opening, masks, policy, bits);
                }
            }
            log += 1;
        };
        println!(
            "tanuki layout active_bits={} with_arithmetic_pads={} active_words={} packed_words={} native_products={} projected_products={} quotient_bits={}",
            relation.bits,
            pads.data_bits(),
            masks.committed_words(),
            policy.packed_words(),
            native.product_count(),
            relation.products.len(),
            lifted.quotient_bits,
        );
        frontend.shape = shape;
        frontend.beep = policy;
        frontend.binary_masks = Some(masks);
        Ok(Self {
            frontend,
            word,
            native,
            lifted,
            native_masks,
            projection_masks,
            pads,
            bits,
            opening,
            digest,
            geometric_words,
        })
    }

    /// Number of committed 128-bit words before encoding.
    pub fn packed_words(&self) -> usize {
        self.frontend.beep.packed_words()
    }

    fn transcript(&self, instance: &[&[Fp]], root: Root, binding: &Binding) -> Blake3Transcript {
        let mut transcript = self.frontend.transcript(instance, root, binding);
        transcript.absorb_slice(b"Halo2 masked projected Tanuki v1");
        transcript.absorb_slice(&self.digest);
        transcript
    }

    /// Synthesize the original statement and prove its compact integer and Akita constraints.
    pub fn prove_circuit<C: Circuit<Fp>>(
        &self,
        circuit: &C,
        instance: &[&[Fp]],
        inputs: &[bool],
    ) -> Result<TanukiProof, String> {
        let key = &self.frontend;
        let evaluated = self
            .word
            .as_ref()
            .map(|word| word.evaluate(inputs))
            .transpose()?;
        let advice = key.circuit_advice(circuit, instance)?;
        let (mut data, values, operands) = key.relation.witness_from_advice(
            instance,
            evaluated.as_deref().unwrap_or(inputs),
            |cell| {
                advice[key
                    .advice_selection
                    .rank(cell)
                    .expect("compiled advice read")]
            },
        )?;
        drop((values, advice));
        data.words.resize((1 << key.shape.log_bits()) / 64, 0);
        let native_pads = self
            .pads
            .fill(&mut data, self.projection_masks, self.native_masks)
            .ok_or("Tanuki arithmetic pads")?;
        stage("Tanuki witness");
        let padded = self.opening.pad(&data).ok_or("Tanuki opening pads")?;
        let committed = CommittedWitness::new(&key.beep, &padded.witness, key.binary_masks)
            .ok_or("Tanuki witness commitment")?;
        let root = committed.root();
        let binding = committed.binding(&key.beep);
        let mut transcript = self.transcript(instance, root, &binding);
        let nonce = grind(&mut transcript);
        stage("Tanuki commit");
        let mut arithmetic = Vec::new();
        let (native, target, projections) = self.arithmetic(
            instance,
            &mut transcript,
            Some((&data, &native_pads)),
            &mut arithmetic,
            &mut &[][..],
        )?;
        stage("Tanuki arithmetic");
        let (bits, terminal) = self
            .bits
            .reduce(
                &native,
                target,
                &projections,
                self.opening.column_start(),
                Some((&data, &padded.witness, &padded.rounds)),
                None,
                &mut transcript,
            )
            .ok_or("Tanuki packed bit sumcheck")?;
        stage("Tanuki bits");
        let (rows, columns, context) = self.opening_weights(&terminal, &mut transcript);
        let openings = projections.map(|claim| claim.projection());
        let claim = packed_claim(&bits, &terminal, &rows, &columns, &openings);
        let opening = self
            .opening(root, &binding, context, Some(&operands))
            .prove_akita(self.opening, &claim, &data, &padded.witness, &committed)
            .ok_or("Tanuki packed witness opening")?;
        stage("Tanuki opening");
        Ok(TanukiProof {
            root,
            binding,
            nonce,
            arithmetic,
            bits,
            opening,
        })
    }

    /// Verify the proof for the supplied public Recovery inputs.
    pub fn verify(&self, instance: &[&[Fp]], proof: TanukiProof) -> bool {
        self.verify_inner(instance, proof).is_some()
    }

    fn verify_inner(&self, instance: &[&[Fp]], proof: TanukiProof) -> Option<()> {
        self.frontend.accepts_instance(instance).then_some(())?;
        let mut transcript = self.transcript(instance, proof.root, &proof.binding);
        check_work(&mut transcript, proof.nonce)?;
        let mut arithmetic = proof.arithmetic.as_slice();
        let (native, target, projections) = self
            .arithmetic(
                instance,
                &mut transcript,
                None,
                &mut Vec::new(),
                &mut arithmetic,
            )
            .ok()?;
        arithmetic.is_empty().then_some(())?;
        let (bits, terminal) = self.bits.reduce(
            &native,
            target,
            &projections,
            self.opening.column_start(),
            None,
            Some(proof.bits),
            &mut transcript,
        )?;
        let (rows, columns, context) = self.opening_weights(&terminal, &mut transcript);
        let openings = projections.map(|claim| claim.projection());
        let claim = packed_claim(&bits, &terminal, &rows, &columns, &openings);
        self.opening(proof.root, &proof.binding, context, None)
            .verify_akita(self.opening, &claim, &proof.opening)
    }

    fn arithmetic(
        &self,
        instance: &[&[Fp]],
        transcript: &mut Blake3Transcript,
        prover: Option<(&Packed, &[Fq2])>,
        output: &mut Vec<u8>,
        input: &mut &[u8],
    ) -> Result<(Vec<Fq2>, Fq2, [bridge::Claim; PROJECTIONS]), &'static str> {
        let timings = prover.is_some() && std::env::var_os("HALO2_BITZ_OPENING_TIMINGS").is_some();
        let started = std::time::Instant::now();
        let relation = &self.frontend.relation;
        let batch = self.lifted.batch(relation, instance, transcript);
        let integers = prover.map(|(data, _)| {
            relation
                .slots
                .iter()
                .map(|slot| {
                    BigInt::from_slice(
                        Sign::Plus,
                        &slot
                            .words()
                            .flat_map(|shape| {
                                let word = data.read(shape);
                                [word as u32, (word >> 32) as u32]
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        });
        let quotient_bytes = self.pads.quotient_bytes();
        let encoded = if let (Some(integers), Some((data, _))) = (&integers, prover) {
            let quotient = self
                .lifted
                .quotient(&batch, integers)
                .ok_or("Tanuki integer equations fail")?;
            let (sign, mut bytes) = self.pads.mask_quotient(data, quotient).to_bytes_le();
            if sign == Sign::Minus || bytes.len() > quotient_bytes {
                return Err("Tanuki masked quotient exceeds its width");
            }
            bytes.resize(quotient_bytes, 0);
            output.extend_from_slice(&bytes);
            bytes
        } else {
            let (bytes, rest) = input
                .split_at_checked(quotient_bytes)
                .ok_or("Tanuki quotient encoding")?;
            *input = rest;
            bytes.to_vec()
        };
        let lifted = std::time::Instant::now();
        transcript.absorb_slice(&encoded);
        let announced = self
            .pads
            .unbias(BigInt::from_bytes_le(Sign::Plus, &encoded));
        let mut primes = Vec::with_capacity(3);
        for _ in 0..3 {
            primes.push(Prime::sample(transcript, &primes));
        }
        let data_words = self
            .geometric_words
            .last()
            .map_or(0, |&(start, len)| start + len);
        let mut claims = Vec::with_capacity(PROJECTIONS);
        for prime in primes {
            let q = Projected(prime);
            let project = |x: &BigInt| [residue(prime, x), 0];
            let p = residue(prime, &self.lifted.modulus);
            let mut tables = self.lifted.project(q, project, &batch, &announced);
            tables.linear.push([p, 0]);
            let values = integers.as_ref().zip(prover).map(|(ints, (data, _))| {
                let mut values: Vec<_> = ints.iter().map(project).collect();
                values.push([self.pads.quotient_residue(data, prime), 0]);
                values
            });
            let pads = prover.map(|(data, _)| self.pads.projection_pads(data, prime));
            let wire = if prover.is_some() {
                Wire::Prove(output)
            } else {
                Wire::Verify(input)
            };
            let mut exchange =
                Exchange::new(q, transcript, wire, self.projection_masks, pads.as_deref());
            let (weights, target) = gates::reduce(
                &mut exchange,
                &self.lifted.groups,
                tables,
                values.as_deref(),
            )
            .ok_or("Tanuki projected sumcheck")?;
            let target = exchange.finish(target).ok_or("Tanuki projected terminal")?;
            let mut coordinates =
                std::array::from_fn(|_| vec![0; data_words + self.pads.word_count()]);
            for (&(start, len), weight) in self.geometric_words.iter().zip(&weights) {
                for (coeffs, mut c) in coordinates.iter_mut().zip(*weight) {
                    for slot in &mut coeffs[start..][..len] {
                        *slot = c;
                        c = prime.mul(c, prime.radix());
                    }
                }
            }
            let quotient_weight = *weights.last().ok_or("missing quotient coefficient")?;
            for (coeffs, mut c) in coordinates.iter_mut().zip(quotient_weight) {
                for word in self.pads.quotient_words() {
                    coeffs[data_words + word] = c;
                    c = prime.mul(c, prime.radix());
                }
            }
            self.pads
                .add_projected(prime, &mut coordinates, &target, data_words);
            for (weights, target) in coordinates.into_iter().zip(target.constant) {
                claims.push(bridge::Claim {
                    modulus: prime.modulus,
                    target: prime.canonical(target),
                    weights: weights.into_iter().map(|c| prime.canonical(c)).collect(),
                });
            }
        }
        let projected = std::time::Instant::now();
        let wire = if prover.is_some() {
            Wire::Prove(output)
        } else {
            Wire::Verify(input)
        };
        let exchange = Exchange::new(
            Akita,
            transcript,
            wire,
            self.native_masks,
            prover.map(|(_, pads)| pads),
        );
        let (mut native, target) = self
            .native
            .reduce(prover.map(|(data, _)| data), exchange)
            .ok_or("Tanuki native sumcheck and lookup")?;
        let start = native.len();
        native.resize(start + self.native_masks.words() * 2, Fq2::ZERO);
        let u = Fq2::from_coordinates([0, 1]);
        for (i, c) in target.terms {
            native[start + 2 * i] = native[start + 2 * i] - c;
            native[start + 2 * i + 1] = native[start + 2 * i + 1] - c * u;
        }
        if timings {
            eprintln!(
                "tanuki_arithmetic integer_ms={:.3} projections_ms={:.3} native_ms={:.3}",
                (lifted - started).as_secs_f64() * 1e3,
                (projected - lifted).as_secs_f64() * 1e3,
                projected.elapsed().as_secs_f64() * 1e3,
            );
        }
        Ok((native, target.constant, claims.try_into().ok().unwrap()))
    }

    fn opening_weights(
        &self,
        terminal: &bridge::Terminal,
        transcript: &mut Blake3Transcript,
    ) -> ([Vec<u128>; 2], Vec<Fq2>, [u8; 32]) {
        let (row, column) = terminal.point.split_at(self.frontend.shape.log_rows());
        let row = eq_table(row);
        let rows =
            std::array::from_fn(|i| row.iter().map(|weight| weight.coordinates()[i]).collect());
        let columns = eq_table(column)
            .into_iter()
            .map(|w| w * terminal.weight)
            .collect();
        let mut context = [0; 32];
        transcript.fill_sampling_bytes(&mut context);
        (rows, columns, context)
    }

    fn opening<'a>(
        &'a self,
        root: Root,
        binding: &'a Binding,
        context: [u8; 32],
        operands: Option<&'a [[bool; 2]]>,
    ) -> Opening<'a> {
        let key = &self.frontend;
        Opening {
            shape: key.shape,
            policy: &key.beep,
            root,
            binding,
            context,
            compact_work: !key.relation.lookups.is_empty(),
            binary_masks: key.binary_masks,
            binary_circuit: if self.word.is_none() {
                key.masked_circuit(operands)
            } else {
                None
            },
        }
    }
}

fn packed_claim<'a>(
    bits: &'a bridge::Proof,
    terminal: &'a bridge::Terminal,
    rows: &'a [Vec<u128>; 2],
    columns: &'a [Fq2],
    projected: &'a [akita::Projection],
) -> akita::Claim<'a> {
    akita::Claim {
        rows,
        columns,
        terminal: terminal.value,
        round_weights: &terminal.round_weights,
        bridge_weights: &terminal.bridge_weights,
        announced_columns: &bits.columns,
        bridge: akita::Bridge::Projected(projected),
    }
}

impl TanukiProof {
    /// Serialize the experimental proof for the compact witness profile.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.root.0.to_vec();
        bytes.extend_from_slice(&self.binding.mixer_seed.expect("compact mixer seed"));
        bytes.extend_from_slice(&self.binding.values);
        bytes.extend_from_slice(&self.nonce.to_le_bytes());
        write_stream(&mut bytes, &self.arithmetic);
        self.bits.write(&mut bytes);
        write_stream(&mut bytes, &self.opening.reduction);
        write_stream(&mut bytes, &self.opening.opening);
        bytes
    }

    /// Decode the proof using the compiled Tanuki key's witness geometry.
    pub fn from_bytes(key: &TanukiKey, mut bytes: &[u8]) -> Option<Self> {
        let result = Self {
            root: Root(take(&mut bytes)?),
            binding: Binding {
                mixer_seed: Some(take(&mut bytes)?),
                values: take(&mut bytes)?,
            },
            nonce: u64::from_le_bytes(take(&mut bytes)?),
            arithmetic: read_stream(&mut bytes)?,
            bits: bridge::Proof::read(&mut bytes, key.frontend.shape.log_bits())?,
            opening: PairedProof {
                reduction: read_stream(&mut bytes)?,
                opening: read_stream(&mut bytes)?,
            },
        };
        bytes.is_empty().then_some(result)
    }
}
