//! Recognize the two wire prefixes used for service keys.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prefix_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_key_prefix(bytes@, result)))]
pub fn has_key_prefix(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || bytes[0] != b'n' || bytes[1] != b'y' || bytes[2] != b'x' {
        return false;
    }

    bytes[3] == b'_'
        || (bytes.len() >= 9
            && bytes[3] == b'i'
            && bytes[4] == b'd'
            && bytes[5] == b'_'
            && bytes[6] == b'a'
            && bytes[7] == b'g'
            && bytes[8] == b'_')
}
