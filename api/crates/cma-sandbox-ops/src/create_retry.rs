//! Retry pacing for an admitted Sandbox Create.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_retry_spec.rs");

/// The durable attempt counts all committed retries, including ordinary retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    create_retry_delay_rule(attempt, running_member_pending, result)
))]
pub fn create_retry_delay_ms(attempt: u32, running_member_pending: bool) -> u64 {
    if running_member_pending && attempt < 12 {
        return 250;
    }
    match attempt {
        0 => 250,
        1 => 500,
        2 => 1_000,
        _ => 2_000,
    }
}
