#![allow(clippy::int_plus_one)]

pub(in crate::plonk) mod assembly;

use ff::{Field, FromUniformBytes};
use pasta_curves::arithmetic::CurveExt;

use super::{
    circuit::{Circuit, ConstraintSystem},
    Error, ProvingKey, VerifyingKey,
};
use crate::{
    arithmetic::CurveAffine,
    poly::{
        commitment::{Blind, Params},
        EvaluationDomain,
    },
};

pub(crate) fn create_domain<C, ConcreteCircuit>(
    params: &Params<C>,
) -> (
    EvaluationDomain<C::Scalar>,
    ConstraintSystem<C::Scalar>,
    ConcreteCircuit::Config,
)
where
    C: CurveAffine,
    ConcreteCircuit: Circuit<C::Scalar>,
{
    let mut cs = ConstraintSystem::default();
    let config = ConcreteCircuit::configure(&mut cs);

    let degree = cs.degree();

    let domain = EvaluationDomain::new(degree as u32, params.k);

    (domain, cs, config)
}

/// This backend has no binary circuit, so it cannot check the bindings that a
/// circuit requires.
#[cfg(feature = "unstable-binary-circuits")]
fn reject_binary_bindings<F: Field>(cs: &ConstraintSystem<F>) -> Result<(), Error> {
    if cs.binary_bound_advice.is_empty() {
        Ok(())
    } else {
        Err(Error::BinaryBindingRequired)
    }
}

/// Generate a `VerifyingKey` from an instance of `Circuit`.
pub fn keygen_vk<C, ConcreteCircuit>(
    params: &Params<C>,
    circuit: &ConcreteCircuit,
) -> Result<VerifyingKey<C>, Error>
where
    C: CurveAffine,
    C::Scalar: FromUniformBytes<64>,
    ConcreteCircuit: Circuit<C::Scalar>,
{
    let (domain, cs, config) = create_domain::<C, ConcreteCircuit>(params);
    #[cfg(feature = "unstable-binary-circuits")]
    reject_binary_bindings(&cs)?;

    let assembly::Assembled {
        cs,
        fixed,
        permutation,
        ..
    } = assembly::assemble(params.k, cs, config, circuit)?;

    let fixed: Vec<_> = fixed
        .into_iter()
        .map(|column| domain.lagrange_from_vec(column))
        .collect();

    let permutation_vk = permutation.build_vk(params, &domain, &cs.permutation);

    let fixed_commitments = fixed
        .iter()
        .map(|poly| {
            params
                .commit_lagrange(poly, Blind::default())
                .to_affine_vartime()
        })
        .collect();

    Ok(VerifyingKey::from_parts(
        domain,
        fixed_commitments,
        permutation_vk,
        cs,
    ))
}

/// Generate a `ProvingKey` from a `VerifyingKey` and an instance of `Circuit`.
pub fn keygen_pk<C, ConcreteCircuit>(
    params: &Params<C>,
    vk: VerifyingKey<C>,
    circuit: &ConcreteCircuit,
) -> Result<ProvingKey<C>, Error>
where
    C: CurveAffine,
    ConcreteCircuit: Circuit<C::Scalar>,
{
    let mut cs = ConstraintSystem::default();
    let config = ConcreteCircuit::configure(&mut cs);
    #[cfg(feature = "unstable-binary-circuits")]
    reject_binary_bindings(&cs)?;

    let cs = cs;

    let assembly::Assembled {
        cs,
        fixed,
        permutation,
        usable_rows,
        rows,
        ..
    } = assembly::assemble(params.k, cs, config, circuit)?;

    let fixed: Vec<_> = fixed
        .into_iter()
        .map(|column| vk.domain.lagrange_from_vec(column))
        .collect();

    let fixed_polys: Vec<_> = fixed
        .iter()
        .map(|poly| vk.domain.lagrange_to_coeff(poly.clone()))
        .collect();

    let fixed_cosets = fixed_polys
        .iter()
        .map(|poly| vk.domain.coeff_to_extended(poly.clone()))
        .collect();

    let permutation_pk = permutation.build_pk(params, &vk.domain, &cs.permutation);

    // Compute l_0(X)
    // TODO: this can be done more efficiently
    let mut l0 = vk.domain.empty_lagrange();
    l0[0] = C::Scalar::ONE;
    let l0 = vk.domain.lagrange_to_coeff(l0);
    let l0 = vk.domain.coeff_to_extended(l0);

    // Compute l_blind(X) which evaluates to 1 for each blinding factor row
    // and 0 otherwise over the domain.
    let mut l_blind = vk.domain.empty_lagrange();
    for evaluation in l_blind[..].iter_mut().rev().take(cs.blinding_factors()) {
        *evaluation = C::Scalar::ONE;
    }
    let l_blind = vk.domain.lagrange_to_coeff(l_blind);
    let l_blind = vk.domain.coeff_to_extended(l_blind);

    // Compute l_last(X) which evaluates to 1 on the first inactive row (just
    // before the blinding factors) and 0 otherwise over the domain
    let mut l_last = vk.domain.empty_lagrange();
    l_last[usable_rows.end] = C::Scalar::ONE;
    debug_assert_eq!(rows, params.n as usize);
    let l_last = vk.domain.lagrange_to_coeff(l_last);
    let l_last = vk.domain.coeff_to_extended(l_last);

    Ok(ProvingKey {
        vk,
        l0,
        l_blind,
        l_last,
        fixed_values: fixed,
        fixed_polys,
        fixed_cosets,
        permutation: permutation_pk,
    })
}

#[cfg(all(test, feature = "unstable-binary-circuits"))]
mod tests {
    use pasta_curves::{pallas, vesta};

    use super::*;
    use crate::{
        circuit::{Layouter, SimpleFloorPlanner, Value},
        plonk::{Advice, Column},
    };

    /// Assigns one cell of a column that, when `DELEGATED`, only a binary circuit
    /// constrains.
    struct Delegated<const DELEGATED: bool>;

    impl<const DELEGATED: bool> Circuit<pallas::Base> for Delegated<DELEGATED> {
        type Config = Column<Advice>;
        type FloorPlanner = SimpleFloorPlanner;

        fn without_witnesses(&self) -> Self {
            Self
        }

        fn configure(meta: &mut ConstraintSystem<pallas::Base>) -> Self::Config {
            let column = meta.advice_column();
            if DELEGATED {
                meta.require_binary_binding(column);
            }
            column
        }

        fn synthesize(
            &self,
            column: Self::Config,
            mut layouter: impl Layouter<pallas::Base>,
        ) -> Result<(), Error> {
            layouter.assign_region(
                || "delegated",
                |mut region| {
                    region.assign_advice(
                        || "cell",
                        column,
                        0,
                        || Value::known(pallas::Base::ONE),
                    )?;
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn native_keygen_rejects_cells_that_require_binary_bindings() {
        let params = Params::<vesta::Affine>::new(4);
        assert!(matches!(
            keygen_vk(&params, &Delegated::<true>),
            Err(Error::BinaryBindingRequired)
        ));
        let vk = keygen_vk(&params, &Delegated::<false>).unwrap();
        assert!(matches!(
            keygen_pk(&params, vk, &Delegated::<true>),
            Err(Error::BinaryBindingRequired)
        ));
    }
}
