//! The inner statement: the BLAKE3 hash of a secret message is public.
//!
//! The message has `blocks` blocks of 64 bytes. The hash is in the
//! derive-key mode, so the statement has one compression for each block.
//! The Pallas side holds the two public words of the digest.

use recursion::{
    blake3::derive_key,
    native::sample_bytes,
    statement::{Public, Statement, StatementError},
    Circuit,
};

/// The context string of the hash of the inner statement.
pub const CONTEXT: &str = "first recursion inner statement";

/// The recursion profile of the task text, with the Pallas claims.
pub const RECURSION_LADDER: &str = "beep:6-8+noweights+gkrcoef+cap5+rtx+hints+defer+deferp+lift7";

/// The same profile with SHA3 in each hash role: the Merkle leaves, the
/// Merkle nodes and the transcripts. The sponge of `sha3t` takes the
/// place of the chained BLAKE3 state of `rtx`.
pub const SHA3_LADDER: &str = "beep:6-8+noweights+gkrcoef+cap5+hints+defer+deferp+lift7+sha3";

/// The secret message of the test statement.
pub fn message(blocks: usize) -> Vec<u8> {
    sample_bytes(0x1e57, 64 * blocks)
}

/// Build and compile the inner statement for a secret message.
pub fn statement(message: &[u8], ladder: &str) -> Result<Statement, StatementError> {
    statement_with_context(CONTEXT, message, ladder)
}

/// The same statement with another context string of the hash. It has the
/// same sizes and another key.
pub fn statement_with_context(
    context: &str,
    message: &[u8],
    ladder: &str,
) -> Result<Statement, StatementError> {
    let mut circuit = Circuit::new(false);
    let mut public = Public::default();
    let build = |circuit: &mut Circuit, public: &mut Public| {
        let wires = circuit.input_bytes(message)?;
        let digest = derive_key(circuit, context, &wires, 32)?;
        let value = blake3::derive_key(context, message);
        for (half, bytes) in value.chunks_exact(16).enumerate() {
            let word = u128::from_le_bytes(bytes.try_into().expect("16 bytes"));
            public.publish(circuit, &digest[128 * half..128 * (half + 1)], word)?;
        }
        Ok(())
    };
    build(&mut circuit, &mut public).map_err(StatementError::Gadget)?;
    Statement::compile(circuit, &public, ladder, 18)
}
