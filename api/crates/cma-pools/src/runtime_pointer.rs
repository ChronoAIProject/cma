//! Stored image pointer identifiers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_pointer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures digest_identifier(value, r)))]
pub fn valid_digest(value: &str) -> bool {
    digest_bytes(value.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures digest_bytes_rule(bytes@, r)))]
pub(crate) fn digest_bytes(bytes: &[u8]) -> bool {
    if bytes.len() != 71
        || bytes[0] != b's'
        || bytes[1] != b'h'
        || bytes[2] != b'a'
        || bytes[3] != b'2'
        || bytes[4] != b'5'
        || bytes[5] != b'6'
        || bytes[6] != b':'
    {
        return false;
    }
    let mut index = 7;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 71, 7 <= index <= 71,
            digest_prefix(bytes@),
            forall |i: int| 7 <= i < index ==> hex_digit(#[trigger] bytes@[i]),
        decreases 71 - index,
    ))]
    while index < 71 {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            return false;
        }
        index += 1;
    }
    true
}
