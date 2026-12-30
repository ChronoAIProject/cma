#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("state_spec.rs");

// Rule — Recognize only the seven ASCII letters of running with either case at each position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == runtime_state_is_running(bytes@)))]
pub fn is_running(bytes: &[u8]) -> bool {
    bytes.len() == 7
        && matches!(bytes[0], b'r' | b'R')
        && matches!(bytes[1], b'u' | b'U')
        && matches!(bytes[2], b'n' | b'N')
        && matches!(bytes[3], b'n' | b'N')
        && matches!(bytes[4], b'i' | b'I')
        && matches!(bytes[5], b'n' | b'N')
        && matches!(bytes[6], b'g' | b'G')
}
