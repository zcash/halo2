//! A small statement with product rows over GF(2^128), bit gates and
//! products in the Pallas relation. It is a child for the verifier
//! circuit: its proof has a product-row sumcheck and a Pallas product
//! sumcheck with rounds.

use ff::{Field, PrimeField};
use pasta_curves::pallas::Base as Fp;
use recursion::{
    blake3::derive_key,
    native::{sample, sample_bytes},
};

use crate::{
    dual::{Bytes, V},
    outer::{OuterError, Product, Witness},
    step::{publish_gf, publish_word},
};

/// The context string of the hash of this statement.
pub const CONTEXT: &str = "second level rows statement";

/// Build the statement with `rows` product rows and `products` Pallas
/// products. The public values are the two halves of a BLAKE3 digest of a
/// secret message, the value of a secret polynomial at a secret point,
/// and the end of a chain of Pallas products of two secret elements.
pub fn rows_statement(rows: usize, products: usize) -> Result<Witness, OuterError> {
    let mut v = V::new();
    let build = |v: &mut V| {
        // Bit gates: one BLAKE3 hash.
        let message = sample_bytes(0x2e57, 64);
        let wires = v.circuit.input_bytes(&message)?;
        let digest = derive_key(&mut v.circuit, CONTEXT, &wires, 32)?;
        let digest = Bytes::new(digest, blake3::derive_key(CONTEXT, &message).to_vec());
        publish_word(v, &digest.slice(0, 16))?;
        publish_word(v, &digest.slice(16, 16))?;
        // Product rows: the Horner evaluation of secret words at a secret point.
        let point = v.input_word(sample(0x70))?;
        let mut value = v.input_word(sample(0x71))?;
        for row in 0..rows {
            let word = v.input_word(sample(0x72 + row as u64))?;
            value = v.mul_add(&value, &point, &word)?;
        }
        publish_gf(v, &value)?;
        // Pallas products: `p = p * a + b` from two secret elements.
        let secret = |v: &mut V, seed: u64| {
            let mut wide = [0u8; 64];
            wide.copy_from_slice(&sample_bytes(seed, 64));
            let value = <Fp as ff::FromUniformBytes<64>>::from_uniform_bytes(&wide);
            let bytes = v.input_bytes(value.to_repr().as_ref())?;
            v.field(&bytes, "secret element")
        };
        let a = secret(v, 0xa)?;
        let b = secret(v, 0xb)?;
        let mut chain = v.pallas.mul(a, b);
        for _ in 1..products {
            chain = v
                .pallas
                .define(&[Product::of(chain, a)], &[(Fp::ONE, b)], Fp::ZERO);
        }
        v.pallas.publish(chain);
        Ok(())
    };
    build(&mut v).map_err(OuterError::Gadget)?;
    Witness::new(v)
}
