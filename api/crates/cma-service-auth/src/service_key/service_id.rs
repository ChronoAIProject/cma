#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_id_spec.rs");

/// Rule — A service ID has the lowercase, hyphenated spelling of a non-nil UUID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == service_id_spelling(bytes@)))]
pub fn valid_service_id(bytes: &[u8]) -> bool {
    if bytes.len() != 36 {
        return false;
    }
    let mut nonzero = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes.len() == 36,
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> service_id_byte(i, #[trigger] bytes@[i]),
            nonzero == (exists |i: int| 0 <= i < index
                && nonzero_service_id_digit(i, #[trigger] bytes@[i])),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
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
        index += 1;
    }
    nonzero
}
