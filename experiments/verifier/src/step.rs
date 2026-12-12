//! The outer statements of the milestones, built for a given inner proof.

use ff::PrimeField;
use halo2_proofs::plonk::bitz::recursion_api::{
    ClaimValues, ExpClaimValues, GateClaimValues, KeccakClaimValues, KeccakLayerValues, KeyLayout,
    PallasClaimValues, RowClaimValues,
};
use pasta_curves::pallas::Base as Fp;
use recursion::GadgetError;

use crate::{
    core::{self, Core, OpeningInputs},
    dual::{Bytes, Options, V},
    outer::Pv,
    pallas::{self, Outcome},
};

/// The outer ladder of the measurements: the plain clear profile.
pub const OUTER_LADDER: &str = "beep:6-8";

/// The outer ladder of a proof that a next level verifies: the switches
/// of the inner recursion profile, with SHA3 in each hash role. `defer`
/// and `deferp` have no effect on a key with product rows.
pub const OUTER_SHA3_LADDER: &str = "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+sha3";

/// Make a field element public: the 32 bytes hold its canonical form.
/// Bit 255 is zero. The other 255 bits are an integer below the modulus.
pub fn publish_field(v: &mut V, bytes: &Bytes, label: &str) -> Result<Pv, GadgetError> {
    let cell = v.field(bytes, label)?;
    v.pallas.publish(cell);
    Ok(cell)
}

/// Make 16 bytes public as one cell of 128 bits.
pub fn publish_word(v: &mut V, bytes: &Bytes) -> Result<(), GadgetError> {
    if bytes.len() != 16 {
        return Err(GadgetError::Length);
    }
    let value = u128::from_le_bytes(bytes.value[..].try_into().expect("16 bytes"));
    let cell = v.bound(&bytes.wires, Fp::from_u128(value))?;
    v.pallas.publish(cell);
    Ok(())
}

/// The statement of M1: "a BEEP opening verifies for the commitment with
/// this root". The claim that BEEP opens is a private input. The public
/// values are the two halves of the root.
pub fn opening(layout: &KeyLayout, proof: &[u8], inputs: &OpeningInputs) -> Result<V, GadgetError> {
    let mut v = V::for_profile(&layout.beep);
    let root = core::verify_opening(&mut v, layout, proof, inputs)?;
    publish_word(&mut v, &root.slice(0, 16))?;
    publish_word(&mut v, &root.slice(16, 16))?;
    v.part("public");
    Ok(v)
}

/// The statement of the binary side of the core: the four transcripts and
/// each check over GF(2^128), for the given public inputs of the inner
/// statement. The public values are the inner public inputs.
pub fn binary_side(
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core), GadgetError> {
    let (v, core, _) = binary_side_cells(layout, instance, proof)?;
    Ok((v, core))
}

fn binary_side_cells(
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core, Vec<Vec<Pv>>), GadgetError> {
    binary_side_with(V::for_profile(&layout.beep), layout, instance, proof)
}

fn binary_side_with(
    mut v: V,
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core, Vec<Vec<Pv>>), GadgetError> {
    let mut columns = Vec::with_capacity(instance.len());
    let mut public = Vec::with_capacity(instance.len());
    for column in instance {
        let mut bytes = Vec::with_capacity(column.len());
        let mut cells = Vec::with_capacity(column.len());
        for value in column {
            let input = v.input_bytes(value.to_repr().as_ref())?;
            cells.push(publish_field(&mut v, &input, "inner public input")?);
            bytes.push(input);
        }
        columns.push(bytes);
        public.push(cells);
    }
    let proof = v.input_bytes(proof)?;
    v.part("public");
    let core = core::verify(&mut v, layout, &columns, &proof)?;
    Ok((v, core, public))
}

/// The statement of the whole core without public claims (M3): the
/// binary side, the Pallas side and the lift. The public values are the
/// inner public inputs.
pub fn whole_core(
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core, Outcome), GadgetError> {
    whole_core_with(V::for_profile(&layout.beep), layout, instance, proof)
}

/// The same for a prover that cheats: each work nonce of the proof is
/// replaced by a nonce that passes its work check.
pub fn whole_core_reground(
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core, Outcome), GadgetError> {
    let mut v = V::for_profile(&layout.beep);
    v.regrind = true;
    whole_core_with(v, layout, instance, proof)
}

fn whole_core_with(
    v: V,
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<(V, Core, Outcome), GadgetError> {
    let (mut v, core, public) = binary_side_with(v, layout, instance, proof)?;
    let outcome = pallas::verify(&mut v, layout, &core, &public)?;
    Ok((v, core, outcome))
}

/// The outer statement of a scope name, for an inner statement and one
/// proof of it: `opening` (M1), `binary` (M2), `core` (M3) or `claims` (M4).
pub fn build(
    scope: &str,
    layout: &KeyLayout,
    statement: &recursion::statement::Statement,
    proof: &[u8],
) -> Result<V, GadgetError> {
    build_with(Options::default(), scope, layout, statement, proof)
}

/// The same with the given choices of the circuit, for a measurement.
pub fn build_with(
    options: Options,
    scope: &str,
    layout: &KeyLayout,
    statement: &recursion::statement::Statement,
    proof: &[u8],
) -> Result<V, GadgetError> {
    build_from(
        V::for_profile_with(&layout.beep, options),
        scope,
        layout,
        &statement.instance,
        proof,
    )
}

/// The same on a prepared circuit under construction. A caller sets
/// `regrind` on it for a prover that finds each work nonce again.
pub fn build_from(
    v: V,
    scope: &str,
    layout: &KeyLayout,
    instance: &[Fp],
    proof: &[u8],
) -> Result<V, GadgetError> {
    let instance = [instance.to_vec()];
    match scope {
        "opening" => {
            let (_, core) = binary_side(layout, &instance, proof)?;
            opening(layout, proof, &core.opening)
        }
        "binary" => Ok(binary_side_with(v, layout, &instance, proof)?.0),
        "core" => Ok(whole_core_with(v, layout, &instance, proof)?.0),
        "claims" => claims_with(v, layout, &instance, proof),
        _ => Err(GadgetError::Shape),
    }
}

/// Make an element of GF(2^128) public: one cell of 128 bits.
pub fn publish_gf(v: &mut V, x: &crate::dual::Gf) -> Result<(), GadgetError> {
    let bytes = v.bytes(x)?;
    let outer = std::mem::replace(&mut v.source, "public words of GF(2^128)");
    let cell = v.bound(&bytes.wires, Fp::from_u128(x.value))?;
    v.source = outer;
    v.pallas.publish(cell);
    Ok(())
}

/// The statement of one recursion step (M4): the whole core, with the
/// claims of the inner proof as public values.
///
/// The public values are, in order: the public inputs of the inner
/// statement, the gate claim (z, rho, eta, the point, the scale, the
/// value, the constant), for a key with product rows the row point (tau,
/// r, eta), for a key with Keccak permutations the Keccak point (the
/// output point, the input point, eta, the 23 open equations), for a key
/// with exponent rows their point (tau, the leaf point, eta), and the
/// Pallas claim (tau, the product point, eta, the bit point, the
/// constant, the weight).
pub fn claims(layout: &KeyLayout, instance: &[Vec<Fp>], proof: &[u8]) -> Result<V, GadgetError> {
    claims_with(V::for_profile(&layout.beep), layout, instance, proof)
}

/// The same for a prover that cheats: each work nonce of the proof is
/// replaced by a nonce that passes its work check.
pub fn claims_reground(
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<V, GadgetError> {
    let mut v = V::for_profile(&layout.beep);
    v.regrind = true;
    claims_with(v, layout, instance, proof)
}

fn claims_with(
    v: V,
    layout: &KeyLayout,
    instance: &[Vec<Fp>],
    proof: &[u8],
) -> Result<V, GadgetError> {
    let (mut v, core, outcome) = whole_core_with(v, layout, instance, proof)?;
    publish_claims(&mut v, &core, &outcome)?;
    v.part("public claims");
    Ok(v)
}

/// Make the claims of a verified proof public, in the order of [`claims`].
pub fn publish_claims(v: &mut V, core: &Core, outcome: &Outcome) -> Result<(), GadgetError> {
    let gates = &core.gates;
    let words = gates
        .z
        .iter()
        .chain(&gates.rho)
        .chain([&gates.eta])
        .chain(&gates.point)
        .chain([&gates.scale, &outcome.gate_value, &gates.constant]);
    for word in words {
        publish_gf(v, word)?;
    }
    if let Some(rows) = &gates.rows {
        for word in rows.tau.iter().chain(&rows.r).chain([&rows.eta]) {
            publish_gf(v, word)?;
        }
    }
    if let Some(keccak) = &gates.keccak {
        for word in keccak.claim() {
            publish_gf(v, word)?;
        }
    }
    if let Some(exps) = &gates.exps {
        for word in exps.claim() {
            publish_gf(v, word)?;
        }
    }
    let claim = &outcome.claim;
    let cells = claim
        .tau
        .iter()
        .chain(&claim.products)
        .chain([&claim.eta])
        .chain(&claim.bits)
        .chain([&claim.constant, &claim.weight]);
    for cell in cells {
        v.pallas.publish(*cell);
    }
    Ok(())
}

/// Split the public values of the statement of [`claims`]: the public
/// inputs of the inner statement (`inner_public` values) and the claims.
/// `None` when the list has a wrong length or a GF cell has more than
/// 128 bits.
pub fn claim_values(
    layout: &KeyLayout,
    inner_public: usize,
    public: &[Fp],
) -> Option<(Vec<Fp>, ClaimValues)> {
    let (inner, values, rows) = claim_values_with_rows(layout, inner_public, public)?;
    rows.is_none().then_some((inner, values))
}

/// The claims of a child proof as plain values: the claims of
/// `ClaimValues`, the row point of a key with product rows, and the
/// Keccak point of a key with Keccak permutations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildClaims {
    pub values: ClaimValues,
    pub rows: Option<RowClaimValues>,
    pub keccak: Option<KeccakClaimValues>,
    /// The point of the exponent rows, for a key with exponent rows.
    pub exps: Option<ExpClaimValues>,
}

impl ChildClaims {
    /// The plain values of the claims of a native core. `None` for a key
    /// with lookups.
    pub fn of(claims: &halo2_proofs::plonk::bitz::Claims) -> Option<Self> {
        Some(Self {
            values: claims.values()?,
            rows: claims.row_values(),
            keccak: claims.keccak_values(),
            exps: claims.exp_values(),
        })
    }

    /// The claims of a key from the values. `Key::settle` tells if they
    /// are true.
    pub fn claims(
        &self,
        key: &halo2_proofs::plonk::bitz::Key,
    ) -> halo2_proofs::plonk::bitz::Claims {
        let claims = claims_of(key, &self.values, self.rows.as_ref());
        let claims = match &self.keccak {
            Some(keccak) => key.claims_with_keccak(claims, keccak),
            None => claims,
        };
        match &self.exps {
            Some(exps) => claims.with_exp_values(exps),
            None => claims,
        }
    }
}

/// Split the public values of the statement of [`claims`] for a key
/// without Keccak permutations: the public inputs of the inner statement,
/// the claims, and the row point of the gate claim for a key with
/// product rows.
pub fn claim_values_with_rows(
    layout: &KeyLayout,
    inner_public: usize,
    public: &[Fp],
) -> Option<(Vec<Fp>, ClaimValues, Option<RowClaimValues>)> {
    let (inner, claims) = split_claims(layout, inner_public, public)?;
    (claims.keccak.is_none() && claims.exps.is_none()).then_some((
        inner,
        claims.values,
        claims.rows,
    ))
}

/// Split the public values of the statement of [`claims`] for any key:
/// the public inputs of the inner statement and the claims.
pub fn split_claims(
    layout: &KeyLayout,
    inner_public: usize,
    public: &[Fp],
) -> Option<(Vec<Fp>, ChildClaims)> {
    let mut values = public.iter().copied();
    let inner: Vec<Fp> = values.by_ref().take(inner_public).collect();
    let mut words = |count: usize| {
        (0..count)
            .map(|_| {
                let repr = values.next()?.to_repr();
                let (low, high) = repr.as_ref().split_at(16);
                high.iter()
                    .all(|&byte| byte == 0)
                    .then(|| u128::from_le_bytes(low.try_into().expect("16 bytes")))
            })
            .collect::<Option<Vec<u128>>>()
    };
    let z = words(crate::map::arity(layout.gates))?;
    let rho = words(crate::map::arity(layout.gate_products))?;
    let eta = words(1)?[0];
    let point = words(layout.rows_log + layout.columns_log)?;
    let [scale, value, constant] = words(3)?[..] else {
        return None;
    };
    let rows = if layout.gf_rows {
        let rounds = crate::map::arity(layout.gf_row_count);
        Some(RowClaimValues {
            tau: words(rounds)?,
            r: words(rounds)?,
            eta: words(1)?[0],
        })
    } else {
        None
    };
    let keccak = if layout.keccak_count > 0 {
        let nu = crate::map::arity(layout.keccak_count);
        let output = [words(nu)?, words(12)?];
        let input = [words(nu)?, words(12)?];
        let eta = words(1)?[0];
        let mut layers = Vec::with_capacity(23);
        for round in (0..23).rev() {
            let point = words(12)?;
            let dense = words(9)?;
            let lanes: [u128; 5] = words(5)?.try_into().ok()?;
            layers.push(KeccakLayerValues {
                round,
                point,
                dense,
                lanes,
                value: words(1)?[0],
            });
        }
        Some(KeccakClaimValues {
            output,
            input,
            eta,
            layers,
        })
    } else {
        None
    };
    let exps = if layout.gf_exp_count > 0 {
        let rows = crate::map::arity(layout.gf_exp_count);
        Some(ExpClaimValues {
            tau: words(rows)?,
            leaf: words(rows + crate::exps::TREE)?,
            eta: words(1)?[0],
        })
    } else {
        None
    };
    let mut cells = |count: usize| {
        (0..count)
            .map(|_| values.next())
            .collect::<Option<Vec<Fp>>>()
    };
    let tau = cells(crate::map::arity(layout.equations))?;
    let products = cells(crate::map::arity(layout.products))?;
    let pallas_eta = cells(1)?[0];
    let bits = cells(layout.bit_log)?;
    let [pallas_constant, weight] = cells(2)?[..] else {
        return None;
    };
    if inner.len() != inner_public || values.next().is_some() {
        return None;
    }
    Some((
        inner,
        ChildClaims {
            values: ClaimValues {
                gates: Some(GateClaimValues {
                    z,
                    rho,
                    eta,
                    point,
                    scale,
                    value,
                    constant,
                }),
                pallas: Some(PallasClaimValues {
                    tau,
                    products,
                    eta: pallas_eta,
                    bits,
                    constant: pallas_constant,
                    weight,
                }),
            },
            rows,
            keccak,
            exps,
        },
    ))
}

/// The claims of a key from the split public values. `Key::settle`
/// tells if they are true.
pub fn claims_of(
    key: &halo2_proofs::plonk::bitz::Key,
    values: &ClaimValues,
    rows: Option<&RowClaimValues>,
) -> halo2_proofs::plonk::bitz::Claims {
    match rows {
        Some(rows) => key.claims_from_values_with_rows(values, rows),
        None => key.claims_from_values(values),
    }
}
