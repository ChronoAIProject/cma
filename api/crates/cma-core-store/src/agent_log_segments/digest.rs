use mongodb::bson::{spec::BinarySubtype, Binary};
use sha2::{Digest, Sha256};

use super::corrupt;
use layer2_core::sandbox::store::SandboxStoreError;

pub const VERSION: &str = crate::rules::SEGMENT_DIGEST_VERSION;

pub fn binary(bytes: impl Into<Vec<u8>>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes: bytes.into(),
    }
}

// formal: core — Require the generic binary representation of a full digest. | BSON boundary | Observe the binary subtype and count its bytes. | rules::segment_digest_shape
pub fn valid_digest(value: &Binary) -> bool {
    crate::rules::segment_digest_shape(value.subtype == BinarySubtype::Generic, value.bytes.len())
}

/// All lengths are unsigned 64-bit big-endian byte lengths. Numeric manifest
/// fields are nonnegative signed BSON integers, hashed as big-endian u64.
pub fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

pub fn leaf(agent: &str, incarnation: &str, seq: i64, raw: &[u8]) -> Binary {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent-log.leaf.sha256_raw_bson_v1\0");
    field(&mut hash, agent.as_bytes());
    field(&mut hash, incarnation.as_bytes());
    hash.update(seq.to_be_bytes());
    field(&mut hash, raw);
    binary(hash.finalize().to_vec())
}

pub fn incarnation(agent: &layer2_core::sandbox::Agent) -> String {
    incarnation_fields(agent.id.as_str(), &agent.creation_key, &agent.created_at)
}

pub fn incarnation_fields(id: &str, creation_key: &str, created_at: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent-log.incarnation.v1\0");
    for value in [id, creation_key, created_at] {
        field(&mut hash, value.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

// formal: core — Match the addressed retained leaf against the observed digest bytes. | BSON boundary | Borrow the two binary payloads without interpreting their subtypes. | rules::check_leaf_bytes
pub fn check_leaf(leaves: &Binary, offset: i64, actual: &Binary) -> Result<(), SandboxStoreError> {
    crate::rules::check_leaf_bytes(&leaves.bytes, offset, &actual.bytes).map_err(|()| corrupt())
}
