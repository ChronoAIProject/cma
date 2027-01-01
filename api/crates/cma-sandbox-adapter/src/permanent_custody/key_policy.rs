use super::MAX_OBJECT_BYTES;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("key_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_operation_rule(original, canonical, allowed)))]
pub fn custody_operation_is_canonical(original: &str, canonical: &str) -> bool {
    original == canonical && canonical != "00000000-0000-0000-0000-000000000000"
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures custody_key_parts_rule(parts@, key)))]
pub fn custody_key_parts<'a>(parts: &[&'a str]) -> Option<(&'a str, &'a str)> {
    if parts.len() != 3 || parts[0] != "retirement-v1" {
        return None;
    }
    Some((parts[1], parts[2]))
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_key_owner_rule(operation, expected, allowed)))]
pub fn custody_key_owner(operation: &str, expected: &str) -> bool {
    operation == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_read_fields_rule(key_digest, expected_digest, generation, size, allowed)))]
pub fn custody_read_fields_allowed(
    key_digest: &str,
    expected_digest: &str,
    generation: Option<u64>,
    size: u64,
) -> bool {
    key_digest == expected_digest
        && matches!(generation, Some(value) if value > 0)
        && size <= MAX_OBJECT_BYTES as u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_key_admission_rule(operation, canonical, content_allowed, allowed)))]
pub fn custody_key_admitted(operation: &str, canonical: &str, content_allowed: bool) -> bool {
    custody_operation_is_canonical(operation, canonical) && content_allowed
}
