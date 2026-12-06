use std::{fs, path::PathBuf};

use ff::PrimeField;
use pasta_curves::pallas::Base as Fp;

use super::RecoveryKey;

pub(super) fn check(key: &RecoveryKey, shape: &[Vec<Fp>], circuit: &[u8], case: &[u8]) {
    assert_eq!(key.circuit_description(), circuit, "pinned circuit changed");

    let count = shape.iter().map(Vec::len).sum::<usize>();
    let (inputs, bytes) = case.split_at(count * 32);
    let mut fields = inputs.chunks_exact(32).map(|bytes| {
        Fp::from_repr_vartime(bytes.try_into().unwrap()).expect("canonical public input")
    });
    let instances: Vec<Vec<Fp>> = shape
        .iter()
        .map(|column| fields.by_ref().take(column.len()).collect())
        .collect();

    let proof = key
        .read_proof(&instances, bytes)
        .expect("decode pinned proof");
    assert_eq!(proof.to_bytes(), bytes);
    assert!(key.verify(&instances, &proof));
    assert!(
        key.read_proof(&instances, &bytes[..bytes.len() - 1])
            .is_none()
    );

    let mut padded = bytes.to_vec();
    padded.push(0);
    assert!(key.read_proof(&instances, &padded).is_none());
}

pub(super) fn write(name: &str, key: &RecoveryKey, instances: &[Vec<Fp>], proof: &[u8]) {
    let directory = std::env::var_os("IRONWOOD_FRI_FIXTURE_DIR").map_or_else(
        || std::env::temp_dir().join("ironwood-fri-generated"),
        PathBuf::from,
    );
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join(format!("{name}.circuit")),
        key.circuit_description(),
    )
    .unwrap();
    let mut case = Vec::new();
    for field in instances.iter().flatten() {
        case.extend_from_slice(field.to_repr().as_ref());
    }
    case.extend_from_slice(proof);
    fs::write(directory.join(format!("{name}.bin")), case).unwrap();
    println!("{name} proof_bytes={}", proof.len());
}
