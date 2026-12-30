#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("canonical_uuid_spec.rs");

/// The canonical UUID spelling is lowercase, hyphenated, and non-nil.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == canonical_uuid_rule(value.spec_bytes())))]
pub fn canonical_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let mut nonzero = false;
    let mut positions = 0..bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(),
            bytes.len() == 36,
            positions.start <= positions.end == bytes.len(),
            forall |i: int| 0 <= i < positions.start ==> uuid_byte(i, #[trigger] bytes@[i]),
            nonzero == (exists |i: int| 0 <= i < positions.start && nonzero_uuid_digit(i, #[trigger] bytes@[i])),
        decreases positions.end - positions.start
    ))]
    loop {
        let Some(index) = positions.next() else {
            return nonzero;
        };
        let byte = bytes[index];
        if matches!(index, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return false;
            }
        } else {
            if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
                return false;
            }
            nonzero |= byte != b'0';
        }
    }
}
