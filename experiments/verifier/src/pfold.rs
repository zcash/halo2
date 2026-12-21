//! EXPERIMENT (Pallas fold): the check of a fold of Pallas claims over
//! cells of the Pallas side.
//!
//! The steps are the steps of `Key::check_fold_pallas` in
//! `proof/deferred/pallas_fold.rs`, in their order: the transcript of the
//! fold, the sumcheck over the bits, the sumcheck over the product terms
//! and the sumcheck over the equations. The check reads no entry of a
//! matrix. Its result is the one claim that stays open.
//!
//! The arithmetic is in the Pallas relation of the outer circuit. A value
//! of the proof is 32 bytes in canonical form. A challenge of the fold is
//! 31 bytes: an integer below `2^248`, so one cell reads it and its bytes
//! are its canonical form.

use ff::{Field, PrimeField};
use halo2_proofs::plonk::bitz::{recursion_api::KeyLayout, BinaryWire, FoldedPallasValues};
use pasta_curves::pallas::Base as Fp;
use recursion::GadgetError;

use crate::{
    dual::{Bytes, Reader, Tx, V},
    map,
    outer::{Product, Pv},
    pallas::{check_canonical, PallasClaim},
};

/// The domain of the transcript of a fold of Pallas claims.
pub const DOMAIN: &str = "Halo2 BitZ deferred Pallas claim fold v1";
/// The work bits of one challenge (`Io::WORK_BITS`).
const WORK_BITS: usize = 2;
/// The bytes of one challenge of the fold.
const CHALLENGE_BYTES: usize = 31;

/// The sizes of the Pallas matrices of a key, as logarithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    /// The variables of the Pallas bit sumcheck.
    pub bits: usize,
    pub equations: usize,
    pub products: usize,
}

impl Sizes {
    /// The sizes of a key.
    pub fn of(layout: &KeyLayout) -> Self {
        Self {
            bits: layout.bit_log,
            equations: map::arity(layout.equations),
            products: map::arity(layout.products),
        }
    }

    /// The number of field elements of the claim of a fold.
    pub fn folded_len(&self) -> usize {
        self.equations + self.products + 1 + self.bits + 1 + 1
    }

    /// The length of the proof of a fold of `inputs` inputs
    /// (`pallas_fold_prove`).
    pub fn proof_len(&self, inputs: usize) -> usize {
        // A round: two elements and a nonce of 2 bytes.
        let rounds = self.bits + 1 + self.products + self.equations;
        66 * rounds + 32 * (inputs + 4) + 2 * 4
    }
}

/// A value of the Pallas field: its cell and the 32 bytes of its
/// canonical form.
#[derive(Clone)]
pub struct Element {
    pub cell: Pv,
    pub bytes: Bytes,
}

/// The Pallas claim of a proof (`PallasClaim` in `proof/deferred.rs`).
#[derive(Clone)]
pub struct ProofClaim {
    pub tau: Vec<Element>,
    pub products: Vec<Element>,
    pub eta: Element,
    pub bits: Vec<Element>,
    pub constant: Element,
    pub weight: Element,
}

/// The claim of a fold (`FoldedPallasClaim`).
#[derive(Clone)]
pub struct FoldedClaim {
    pub tau: Vec<Element>,
    pub products: Vec<Element>,
    pub eta: Element,
    /// The point of the bits, with one more coordinate for the constant.
    pub point: Vec<Element>,
    pub value: Element,
}

impl FoldedClaim {
    /// The elements in the order of the transcript and of the digest.
    pub fn elements(&self) -> Vec<&Element> {
        self.tau
            .iter()
            .chain(&self.products)
            .chain([&self.eta])
            .chain(&self.point)
            .chain([&self.value])
            .collect()
    }

    /// The canonical bytes of each element, in order.
    pub fn bytes(&self) -> Bytes {
        self.elements()
            .into_iter()
            .fold(Bytes::default(), |mut all, element| {
                all.append(&element.bytes);
                all
            })
    }

    /// The native values.
    pub fn values(&self) -> FoldedPallasValues {
        let cells = |elements: &[Element]| elements.iter().map(|x| x.cell.value).collect();
        FoldedPallasValues {
            tau: cells(&self.tau),
            products: cells(&self.products),
            eta: self.eta.cell.value,
            point: cells(&self.point),
            value: self.value.cell.value,
        }
    }
}

/// One input of a fold.
#[derive(Clone)]
pub enum Input {
    Proof(ProofClaim),
    Folded(FoldedClaim),
}

/// The point of one claim on the extended bit weights of an input.
enum At<'a> {
    /// A point of `bits + 1` coordinates.
    Point(&'a [Element]),
    /// The point `(bits, 0)`: the claimed weight of a proof.
    Bits(&'a [Element]),
    /// The index `2^bits`: the claimed constant of a proof.
    Constant,
}

impl Input {
    fn matrix_point(&self) -> (&[Element], &[Element], &Element) {
        match self {
            Self::Proof(claim) => (&claim.tau, &claim.products, &claim.eta),
            Self::Folded(claim) => (&claim.tau, &claim.products, &claim.eta),
        }
    }

    /// The claims of the input: the point and the value of each one.
    fn entries(&self) -> Vec<(At<'_>, Pv)> {
        match self {
            Self::Proof(claim) => vec![
                (At::Bits(&claim.bits), claim.weight.cell),
                (At::Constant, claim.constant.cell),
            ],
            Self::Folded(claim) => vec![(At::Point(&claim.point), claim.value.cell)],
        }
    }

    /// The bytes that the transcript of a fold absorbs (`View::encode`).
    fn bytes(&self) -> Bytes {
        match self {
            Self::Proof(claim) => claim
                .tau
                .iter()
                .chain(&claim.products)
                .chain([&claim.eta])
                .chain(&claim.bits)
                .chain([&claim.constant, &claim.weight])
                .fold(Bytes::constant(&[0]), |mut all, element| {
                    all.append(&element.bytes);
                    all
                }),
            Self::Folded(claim) => Bytes::constant(&[1]).concat(&claim.bytes()),
        }
    }

    fn fits(&self, sizes: &Sizes) -> bool {
        let (tau, products, _) = self.matrix_point();
        tau.len() == sizes.equations
            && products.len() == sizes.products
            && match self {
                Self::Proof(claim) => claim.bits.len() == sizes.bits,
                Self::Folded(claim) => claim.point.len() == sizes.bits + 1,
            }
    }
}

/// The integer of bits `range` of a byte string, as a field element.
fn integer(bytes: &[u8], range: std::ops::Range<usize>) -> Fp {
    range.rev().fold(Fp::ZERO, |value, i| {
        value.double() + Fp::from(u64::from(bytes[i / 8] >> (i % 8) & 1))
    })
}

/// The 32 bytes of the canonical form of a cell. The 255 bits are new
/// input wires. A comparison on the wires checks that their integer is
/// below the modulus, and two cells of 128 and 127 bits bind them to the
/// cell.
pub fn canonical(v: &mut V, cell: Pv) -> Result<Element, GadgetError> {
    let repr = cell.value.to_repr();
    v.auxiliary.push((
        "canonical form of a Pallas value".into(),
        v.circuit.inputs.len(),
        255,
    ));
    let mut wires = Vec::with_capacity(256);
    for i in 0..255 {
        wires.push(v.circuit.input_bit(repr[i / 8] >> (i % 8) & 1 == 1)?);
    }
    check_canonical(v, "pallas value is canonical", &wires, true)?;
    let outer = std::mem::replace(&mut v.source, "canonical forms of Pallas values");
    let low = v.bound(&wires[..128], integer(repr.as_ref(), 0..128))?;
    let high = v.bound(&wires[128..], integer(repr.as_ref(), 128..255))?;
    v.source = outer;
    // low + 2^128 high = cell
    v.pallas.constrain(
        &[],
        &[
            (Fp::ONE, low),
            (Fp::from(2).pow([128]), high),
            (-Fp::ONE, cell),
        ],
        Fp::ZERO,
    );
    wires.push(BinaryWire::constant(false));
    Ok(Element {
        cell,
        bytes: Bytes::new(wires, repr.as_ref().to_vec()),
    })
}

/// A field element of 32 input bytes in canonical form, with its cell.
pub fn element(v: &mut V, bytes: Bytes, label: &str) -> Result<Element, GadgetError> {
    Ok(Element {
        cell: v.field(&bytes, label)?,
        bytes,
    })
}

/// The Pallas claim of the child proof as an input of a fold. The
/// challenges get their canonical bytes. `claimed` holds the bytes of the
/// constant and of the weight in the child proof.
pub fn proof_claim(
    v: &mut V,
    claim: &PallasClaim,
    claimed: &[Bytes; 2],
) -> Result<ProofClaim, GadgetError> {
    let mut all = |cells: &[Pv]| {
        cells
            .iter()
            .map(|&cell| canonical(v, cell))
            .collect::<Result<Vec<_>, _>>()
    };
    let tau = all(&claim.tau)?;
    let products = all(&claim.products)?;
    let bits = all(&claim.bits)?;
    Ok(ProofClaim {
        tau,
        products,
        eta: canonical(v, claim.eta)?,
        bits,
        constant: Element {
            cell: claim.constant,
            bytes: claimed[0].clone(),
        },
        weight: Element {
            cell: claim.weight,
            bytes: claimed[1].clone(),
        },
    })
}

/// The claim of a fold as private inputs: 32 bytes for each element.
pub fn input_folded_claim(
    v: &mut V,
    sizes: &Sizes,
    values: &FoldedPallasValues,
) -> Result<FoldedClaim, GadgetError> {
    if values.tau.len() != sizes.equations
        || values.products.len() != sizes.products
        || values.point.len() != sizes.bits + 1
    {
        return Err(GadgetError::Shape);
    }
    let mut one = |value: &Fp| {
        let bytes = v.input_bytes(value.to_repr().as_ref())?;
        element(v, bytes, "accumulated pallas claim is canonical")
    };
    let mut all = |values: &[Fp]| values.iter().map(&mut one).collect::<Result<Vec<_>, _>>();
    let tau = all(&values.tau)?;
    let products = all(&values.products)?;
    let point = all(&values.point)?;
    Ok(FoldedClaim {
        tau,
        products,
        eta: one(&values.eta)?,
        point,
        value: one(&values.value)?,
    })
}

/// Read one field element of the fold proof and absorb it (`Io::field`).
fn field(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Pv, GadgetError> {
    let bytes = proof.take(32)?;
    tx.absorb(v, &bytes)?;
    v.field(&bytes, "pallas fold value is canonical")
}

/// One challenge, after its work nonce of 2 bytes (`Io::challenge`).
fn challenge(v: &mut V, tx: &mut Tx, proof: &mut Reader) -> Result<Element, GadgetError> {
    tx.short_work(v, "pallas fold work", &proof.take(2)?, WORK_BITS)?;
    let bytes = tx.sample(v, CHALLENGE_BYTES)?;
    let outer = std::mem::replace(&mut v.source, "challenges of the pallas fold");
    let cell = v.bound(&bytes.wires, integer(&bytes.value, 0..8 * CHALLENGE_BYTES))?;
    v.source = outer;
    Ok(Element {
        cell,
        bytes: bytes.concat(&Bytes::constant(&[0])),
    })
}

/// The verifier of one sumcheck: the point and the last claim. A round is
/// `claim = c0 + x (claim - 2 c0 + c2 (x - 1))`: two rows.
fn rounds(
    v: &mut V,
    tx: &mut Tx,
    proof: &mut Reader,
    variables: usize,
    mut claim: Pv,
) -> Result<(Vec<Element>, Pv), GadgetError> {
    let mut point = Vec::with_capacity(variables);
    for _ in 0..variables {
        let c0 = field(v, tx, proof)?;
        let c2 = field(v, tx, proof)?;
        let x = challenge(v, tx, proof)?;
        v.part("pallas fold transcript");
        let shifted = Product {
            right_shift: -Fp::ONE,
            ..Product::of(c2, x.cell)
        };
        let inner = v.pallas.define(
            &[shifted],
            &[(Fp::ONE, claim), (-Fp::from(2), c0)],
            Fp::ZERO,
        );
        claim = v
            .pallas
            .define(&[Product::of(x.cell, inner)], &[(Fp::ONE, c0)], Fp::ZERO);
        point.push(x);
        v.part("pallas fold checks");
    }
    Ok((point, claim))
}

/// eq(a, b) for two points. Two rows for each coordinate: the factor
/// `1 - x - y + 2 x y` and the product so far.
fn eq_at(v: &mut V, a: &[Element], b: &[Element]) -> Pv {
    let mut all: Option<Pv> = None;
    for (x, y) in a.iter().zip(b) {
        let double = Product {
            scale: Fp::from(2),
            ..Product::of(x.cell, y.cell)
        };
        let factor = v.pallas.define(
            &[double],
            &[(-Fp::ONE, x.cell), (-Fp::ONE, y.cell)],
            Fp::ONE,
        );
        all = Some(match all {
            Some(all) => v.pallas.mul(all, factor),
            None => factor,
        });
    }
    all.unwrap_or_else(|| v.pallas.constant(Fp::ONE))
}

/// The powers `x, x^2, ...` of a challenge.
fn powers(v: &mut V, x: Pv, count: usize) -> Vec<Pv> {
    let mut all: Vec<Pv> = Vec::with_capacity(count);
    for i in 0..count {
        all.push(match i {
            0 => x,
            _ => v.pallas.mul(all[i - 1], x),
        });
    }
    all
}

/// Check a fold of `inputs` for the key with the digest `key` (32 bytes,
/// wires or constants). `proof` holds the bytes of the fold proof. Return
/// the claim of the fold.
pub fn check_fold(
    v: &mut V,
    sizes: &Sizes,
    key: &Bytes,
    inputs: &[Input],
    proof: &mut Reader,
) -> Result<FoldedClaim, GadgetError> {
    if inputs.is_empty()
        || key.len() != 32
        || !inputs.iter().all(|input| input.fits(sizes))
        || proof.remaining() != sizes.proof_len(inputs.len())
    {
        return Err(GadgetError::Shape);
    }
    // The transcript absorbs the key, the sizes and each input in full
    // (`Io::new`).
    let mut tx = Tx::new(v, DOMAIN)?;
    tx.absorb(v, key)?;
    tx.absorb_constant(
        v,
        &[
            sizes.bits as u8,
            sizes.equations as u8,
            sizes.products as u8,
        ],
    )?;
    tx.absorb_constant(v, &(inputs.len() as u64).to_le_bytes())?;
    for input in inputs {
        tx.absorb(v, &input.bytes())?;
    }

    // The bits.
    let lambda = challenge(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    let entries: Vec<Vec<(At<'_>, Pv)>> = inputs.iter().map(Input::entries).collect();
    let scales = powers(v, lambda.cell, entries.iter().map(Vec::len).sum());
    let terms: Vec<Product> = entries
        .iter()
        .flatten()
        .zip(&scales)
        .map(|((_, value), &scale)| Product::of(scale, *value))
        .collect();
    let claim = v.pallas.sum(&terms);
    v.part("pallas fold checks");
    let (point, last) = rounds(v, &mut tx, proof, sizes.bits + 1, claim)?;
    let mut weights = Vec::with_capacity(inputs.len());
    for _ in inputs {
        weights.push(field(v, &mut tx, proof)?);
    }
    v.part("pallas fold transcript");
    let (y, low) = point.split_last().ok_or(GadgetError::Shape)?;
    let mut scale = scales.iter();
    let mut terms = Vec::with_capacity(inputs.len());
    for (entries, &weight) in entries.iter().zip(&weights) {
        let mut scaled = Vec::with_capacity(entries.len());
        for (at, _) in entries {
            let eq = match at {
                At::Point(entry) => eq_at(v, entry, &point),
                At::Bits(bits) => {
                    // eq((bits, 0), point) = eq(bits, low) (1 - y)
                    let eq = eq_at(v, bits, low);
                    v.pallas
                        .define(&[Product::of_complement(eq, y.cell)], &[], Fp::ZERO)
                }
                At::Constant => {
                    // eq of the point with the index `2^bits`.
                    let mut eq = y.cell;
                    for x in low {
                        eq = v
                            .pallas
                            .define(&[Product::of_complement(eq, x.cell)], &[], Fp::ZERO);
                    }
                    eq
                }
            };
            let scale = *scale.next().ok_or(GadgetError::Shape)?;
            scaled.push(Product::of(scale, eq));
        }
        let at = v.pallas.sum(&scaled);
        terms.push(Product::of(at, weight));
    }
    let expected = v.pallas.sum(&terms);
    v.p_equal("pallas fold bit sumcheck end", last, expected);
    v.part("pallas fold checks");

    // The products.
    let x = challenge(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    let nu = powers(v, x.cell, inputs.len());
    let terms: Vec<Product> = nu
        .iter()
        .zip(&weights)
        .map(|(&nu, &weight)| Product::of(nu, weight))
        .collect();
    let sum = v.pallas.sum(&terms);
    v.part("pallas fold checks");
    let linear = field(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    let claim = v.pallas.sub(sum, linear);
    let (rho, last) = rounds(v, &mut tx, proof, sizes.products, claim)?;
    let left = field(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    // The equality weight of the product point of each input.
    let mut term_weights = Vec::with_capacity(inputs.len());
    let mut terms = Vec::with_capacity(inputs.len());
    for (input, &nu) in inputs.iter().zip(&nu) {
        let (_, products, eta) = input.matrix_point();
        let term = eq_at(v, products, &rho);
        let scale = v.pallas.mul(nu, eta.cell);
        terms.push(Product::of(scale, term));
        term_weights.push(term);
    }
    let left_weight = v.pallas.sum(&terms);
    // right claim = last - left * left weight
    let right_claim = v.pallas.define(
        &[Product {
            scale: -Fp::ONE,
            ..Product::of(left, left_weight)
        }],
        &[(Fp::ONE, last)],
        Fp::ZERO,
    );
    v.part("pallas fold checks");

    // The equations.
    let omega = challenge(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    let claim = v.pallas.define(
        &[Product::of(omega.cell, right_claim)],
        &[(Fp::ONE, linear)],
        Fp::ZERO,
    );
    v.part("pallas fold checks");
    let (tau, last) = rounds(v, &mut tx, proof, sizes.equations, claim)?;
    let a = field(v, &mut tx, proof)?;
    let d = field(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    let mut a_weight: Option<Pv> = None;
    let mut terms = Vec::with_capacity(inputs.len());
    for ((input, &nu), &term) in inputs.iter().zip(&nu).zip(&term_weights) {
        let (point, _, eta) = input.matrix_point();
        let eq = eq_at(v, point, &tau);
        let equation = v.pallas.mul(nu, eq);
        a_weight = Some(match a_weight {
            Some(sum) => v.pallas.add(sum, equation),
            None => equation,
        });
        let square = v.pallas.mul(eta.cell, eta.cell);
        let scale = v.pallas.mul(square, term);
        terms.push(Product::of(equation, scale));
    }
    let a_weight = a_weight.ok_or(GadgetError::Shape)?;
    let d_weight = v.pallas.sum(&terms);
    let scaled = v.pallas.mul(omega.cell, d);
    let expected = v.pallas.define(
        &[Product::of(a, a_weight), Product::of(scaled, d_weight)],
        &[],
        Fp::ZERO,
    );
    v.p_equal("pallas fold end", last, expected);
    v.part("pallas fold checks");
    let eta = challenge(v, &mut tx, proof)?;
    v.part("pallas fold transcript");
    // value = a + eta (left + eta d)
    let inner = v
        .pallas
        .define(&[Product::of(eta.cell, d)], &[(Fp::ONE, left)], Fp::ZERO);
    let value = v
        .pallas
        .define(&[Product::of(eta.cell, inner)], &[(Fp::ONE, a)], Fp::ZERO);
    let value = canonical(v, value)?;
    v.part("pallas fold checks");
    Ok(FoldedClaim {
        tau,
        products: rho,
        eta,
        point,
        value,
    })
}
