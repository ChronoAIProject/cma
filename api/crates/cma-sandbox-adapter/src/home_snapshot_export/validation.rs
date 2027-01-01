use cma_runtime_wire::home_snapshot_export::MAX_SNAPSHOT_EXPORT_CONVERSATIONS;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validation_spec.rs");

// Rule — Only a parsed capture from a ready snapshot with a nonzero generation supplies signed seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_export_capture_rule(seconds, ready, generation, result)))]
pub fn snapshot_export_capture(seconds: Option<i64>, ready: bool, generation: u64) -> Option<i64> {
    if ready && generation != 0 {
        seconds
    } else {
        None
    }
}

// Rule — The service clock represents exactly nonnegative Unix seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_export_clock_rule(seconds, result)))]
pub fn snapshot_export_clock(seconds: i64) -> Option<u64> {
    if seconds >= 0 {
        Some(seconds as u64)
    } else {
        None
    }
}

// Rule — An export can carry zero through 256 conversation identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_export_count_rule(count, result)))]
pub fn snapshot_export_count_valid(count: usize) -> bool {
    count <= MAX_SNAPSHOT_EXPORT_CONVERSATIONS
}

// Rule — An Agent ID uses 1 through 64 ASCII path bytes and may not start with a period.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_export_agent_rule(bytes@, result)))]
pub fn snapshot_export_agent_valid(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0] != b'.'
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == snapshot_export_agent_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'),
        )
}
