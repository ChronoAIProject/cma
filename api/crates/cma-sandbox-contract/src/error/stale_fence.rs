#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_fence_spec.rs");

// RFC 9110 section 15.5.10 defines the HTTP Conflict response as 409.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_CONFLICT: u16 = 409;

// Rule — Read the body only for an HTTP conflict and preserve the exact decoded fence or failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires status == 409 ==> read_fence.requires(()) && decoded_fence_unique(read_fence),
    ensures stale_fence_conflict_rule(status, read_fence, result),
))]
pub fn stale_fence_from_conflict(
    status: u16,
    read_fence: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    if status == HTTP_CONFLICT {
        read_fence()
    } else {
        None
    }
}
