use crate::archive_source::read_policy::{archive_restore_digest_matches, archive_restore_length_matches};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("readback_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CustodyPolicyFields<'a> {
    pub format: u32,
    pub bucket: &'a str,
    pub metageneration: &'a str,
    pub permanent_hold: bool,
    pub private_uniform_access: bool,
    pub independent_read_only: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObjectReceiptFields<'a> {
    pub key: &'a str,
    pub generation: &'a str,
    pub sha256: &'a str,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures custody_policy_same_rule(expected, actual, matches)))]
pub fn custody_policy_matches(
    expected: CustodyPolicyFields<'_>,
    actual: CustodyPolicyFields<'_>,
) -> bool {
    expected.format == actual.format
        && expected.bucket == actual.bucket
        && expected.metageneration == actual.metageneration
        && expected.permanent_hold == actual.permanent_hold
        && expected.private_uniform_access == actual.private_uniform_access
        && expected.independent_read_only == actual.independent_read_only
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures custody_receipt_same_rule(expected, actual, matches)))]
pub fn custody_receipt_matches(
    expected: ObjectReceiptFields<'_>,
    actual: ObjectReceiptFields<'_>,
) -> bool {
    expected.key == actual.key
        && expected.generation == actual.generation
        && expected.sha256 == actual.sha256
        && expected.bytes == actual.bytes
}

// Keep the library's serialized bytes and map only its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures custody_policy_digest_input_rule(serialized, input)))]
pub fn custody_policy_digest_input<T, E>(serialized: Result<T, E>) -> Result<T, &'static str> {
    match serialized {
        Ok(bytes) => Ok(bytes),
        Err(_) => Err(super::REFUSED),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures custody_readback_bytes_rule(observed_len, expected_len, observed_digest, expected_digest, matches)))]
pub fn custody_readback_bytes_match(
    observed_len: u64,
    expected_len: u64,
    observed_digest: Option<&str>,
    expected_digest: &str,
) -> bool {
    archive_restore_length_matches(observed_len, expected_len)
        && matches!(observed_digest, Some(actual) if archive_restore_digest_matches(actual, expected_digest))
}
