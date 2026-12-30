//! Canonical version-4 UUIDs in completeness statements.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_uuid_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_v4_uuid_rule(bytes@, result)))]
pub fn canonical_v4_uuid(bytes: &[u8]) -> bool {
    if bytes.len() != 36 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 36,
            index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> uuid_position(i, #[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        };
        if !valid {
            return false;
        }
        index += 1;
    }
    true
}
