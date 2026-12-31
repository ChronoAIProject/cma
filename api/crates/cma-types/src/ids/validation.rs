//! Byte-level checks for typed identifiers and hexadecimal keys.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

/// Rule — The identifier must begin with the complete supplied prefix and end with 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures id_bytes_result(value@, prefix@, result)))]
pub fn id_bytes(value: &[u8], prefix: &[u8]) -> bool {
    if value.len() < prefix.len() || value.len() - prefix.len() != 32 || !byte_prefix(value, prefix)
    {
        return false;
    }
    lower_hex(&value[prefix.len()..value.len()], 32)
}

/// Rule — A borrowed byte sequence must start with every byte of the supplied prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefix_result(bytes@, prefix@, result)))]
pub fn byte_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= prefix.len(), bytes.len() >= prefix.len(), is_prefix_to(bytes@, prefix@, i as int), decreases prefix.len() - i))]
    while i < prefix.len() {
        if bytes[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Rule — A digest or identifier suffix has the requested width and only lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hex_result(bytes@, width, result)))]
pub fn lower_hex(bytes: &[u8], width: usize) -> bool {
    if bytes.len() != width {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant i <= bytes.len(), hex_prefix(bytes@, i as int), decreases bytes.len() - i))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        i += 1;
    }
    true
}
