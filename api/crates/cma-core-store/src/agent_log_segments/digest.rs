use mongodb::bson::{spec::BinarySubtype, Binary};

use super::codec_rules::{self as rules, DigestPart};
use sha2::{Digest, Sha256};

use super::corrupt;
use layer2_core::sandbox::store::SandboxStoreError;

pub const VERSION: &str = crate::rules::SEGMENT_DIGEST_VERSION;

// formal: core — Attach the BSON Generic subtype to the original digest bytes. | BSON | Encode the selected subtype and return the supplied bytes. | agent_log_segments::codec_rules::generic_binary_parts
pub fn binary(bytes: impl Into<Vec<u8>>) -> Binary {
    let (subtype, bytes) = rules::generic_binary_parts(bytes.into());
    Binary {
        subtype: subtype.into(),
        bytes,
    }
}

// formal: core — Require the generic binary representation of a full digest. | BSON boundary | Observe the binary subtype and count its bytes. | rules::segment_digest_shape
pub fn valid_digest(value: &Binary) -> bool {
    crate::rules::segment_digest_shape(value.subtype == BinarySubtype::Generic, value.bytes.len())
}

/// All lengths are unsigned 64-bit big-endian byte lengths. Numeric manifest
/// fields are nonnegative signed BSON integers, hashed as big-endian u64.
// formal: core — Frame the original field bytes with their exact unsigned width. | SHA-256 | Feed the length in big-endian order, then the original byte slice. | agent_log_segments::codec_rules::framed_digest_bytes
pub fn field(hash: &mut Sha256, bytes: &[u8]) {
    let (length, bytes) = rules::framed_digest_bytes(bytes);
    hash.update(length.to_be_bytes());
    hash.update(bytes);
}

// formal: core — Hash the original leaf identity and raw BSON. | SHA-256 | Feed the proved leaf domain and fields. | agent_log_segments::codec_rules::leaf_digest_input
pub fn leaf(agent: &str, incarnation: &str, seq: i64, raw: &[u8]) -> Binary {
    let (domain, parts) = rules::leaf_digest_input(agent, incarnation, seq, raw);
    let output = hash_parts(domain, parts);
    binary(output.to_vec())
}

// formal: core — Select the original Agent incarnation tuple. | Sandbox Agent type | Pass the original identity, creation key and timestamp. | agent_log_segments::codec_rules::incarnation_digest_input
pub fn incarnation(agent: &layer2_core::sandbox::Agent) -> String {
    incarnation_fields(agent.id.as_str(), &agent.creation_key, &agent.created_at)
}

// formal: core — Hash the original Agent incarnation fields. | SHA-256 and Rust formatting | Feed the proved domain and fields and render the digest in lowercase. | agent_log_segments::codec_rules::incarnation_digest_input
pub fn incarnation_fields(id: &str, creation_key: &str, created_at: &str) -> String {
    let (domain, parts) = rules::incarnation_digest_input(id, creation_key, created_at);
    format!("{:x}", hash_parts(domain, parts))
}

// formal: core — Emit the provided digest input in order with the existing framing. | SHA-256 | Apply the planned operation for each input and finish once. | agent_log_segments::codec_rules::framed_digest_bytes
pub(super) fn hash_parts<'a, const N: usize>(
    domain: &str,
    parts: [DigestPart<'a>; N],
) -> sha2::digest::Output<Sha256> {
    let mut hash = Sha256::new();
    hash.update(domain.as_bytes());
    for part in parts {
        match part {
            DigestPart::Text(text) => field(&mut hash, text.as_bytes()),
            DigestPart::Bytes(bytes) => field(&mut hash, bytes),
            DigestPart::Signed(value) => hash.update(value.to_be_bytes()),
        }
    }
    hash.finalize()
}

// formal: core — Match the addressed retained leaf against the observed digest bytes. | BSON boundary | Borrow the two binary payloads without interpreting their subtypes. | rules::check_leaf_bytes
pub fn check_leaf(leaves: &Binary, offset: i64, actual: &Binary) -> Result<(), SandboxStoreError> {
    crate::rules::check_leaf_bytes(&leaves.bytes, offset, &actual.bytes).map_err(|()| corrupt())
}

// formal: core — Compare one original position with its retained leaf. | BSON boundary | Address the leaf with leaf_offset and keep the original arithmetic for a direct caller's invalid coordinates. | agent_log_segments::reads::scan::rules::leaf_offset
pub(super) fn check_leaf_at(
    leaves: &Binary,
    first: i64,
    position: i64,
    actual: &Binary,
) -> Result<(), SandboxStoreError> {
    // A validated Head or Seal keeps these coordinates in the safe integer range.
    let offset =
        super::reads::scan::rules::leaf_offset(position, first).unwrap_or_else(|| position - first);
    check_leaf(leaves, offset, actual)
}
