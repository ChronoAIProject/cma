#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageReference {
    MissingDigest,
    Invalid,
    Valid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oci_name_byte_rule(byte, valid)))]
pub fn oci_name_byte(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'.' | b'_' | b'-' | b'/' | b':')
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oci_name_edge_rule(byte, valid)))]
pub fn oci_name_edge(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z')
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oci_digest_byte_rule(byte, valid)))]
pub fn oci_digest_byte(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// The selected name is an immutable OCI path and the digest is exactly lowercase hex.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oci_reference_valid_rule(name@, digest@, valid)))]
pub fn oci_reference_valid(name: &[u8], digest: &[u8]) -> bool {
    if name.len() == 0 || name.len() > 2048 || digest.len() != 64 {
        return false;
    }
    if !oci_name_edge(name[0]) || !oci_name_edge(name[name.len() - 1]) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant name.len() > 0, name.len() <= 2048, digest.len() == 64,
            oci_edge(name@[0]), oci_edge(name@[name@.len() as int - 1]),
            index <= name.len(),
            forall|i: int| 0 <= i < index ==> oci_name_character(#[trigger] name@[i]),
            forall|i: int| 0 < i < index ==> !(name@[i - 1] == 47u8 && (#[trigger] name@[i]) == 47u8),
        decreases name.len() - index,
    ))]
    while index < name.len() {
        if !oci_name_byte(name[index]) || (index > 0 && name[index - 1] == b'/' && name[index] == b'/') {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant oci_name_valid(name@), digest.len() == 64, index <= digest.len(),
            forall|i: int| 0 <= i < index ==> oci_hex_character(#[trigger] digest@[i]),
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        if !oci_digest_byte(digest[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_reference_rule(parts, result)))]
pub fn image_reference(parts: Option<(&[u8], &[u8])>) -> ImageReference {
    match parts {
        None => ImageReference::MissingDigest,
        Some((name, digest)) if oci_reference_valid(name, digest) => ImageReference::Valid,
        Some(_) => ImageReference::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures positive_generation_rule(generation, valid)))]
pub fn positive_generation(generation: u64) -> bool {
    generation > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures positive_capacity_rule(cpu, memory, valid)))]
pub fn positive_capacity(cpu: u32, memory: u32) -> bool {
    cpu > 0 && memory > 0
}
