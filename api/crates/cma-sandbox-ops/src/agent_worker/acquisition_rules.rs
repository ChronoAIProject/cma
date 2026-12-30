#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acquisition_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. A fresh stale-read seed permits immediate retry. A previously observed refusal doubles the delay of the same live pending work, bounded by the control or ordinary cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_delay_rule(sampled_before, control, previous_seconds, result)))]
pub fn acquisition_delay_seconds(
    sampled_before: bool,
    control: bool,
    previous_seconds: Option<u64>,
) -> u64 {
    if !sampled_before {
        return 0;
    }
    let cap = if control { 4 } else { 30 };
    let proposed = match previous_seconds {
        Some(seconds) => 2 * (seconds as u128),
        None => 0,
    };
    if proposed < 2 {
        2
    } else if proposed >= cap as u128 {
        cap
    } else {
        proposed as u64
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Delay only the identical pending work while the retry time is still in the future.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_wait_rule(same_work, before_retry, result)))]
pub fn acquisition_waiting(same_work: bool, before_retry: bool) -> bool {
    same_work && before_retry
}

// Rule — CLAUDE.md §5, The database is the only authority. Discard an old observation when the bounded backoff cache is full before inserting a new record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_capacity_rule(entries, result)))]
pub fn acquisition_cache_full(entries: usize) -> bool {
    entries >= 1024
}

// Rule — CLAUDE.md §5, The database is the only authority. An observation at or beyond its forget deadline cannot impose later pacing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_tracking_rule(present, before_forget, result)))]
pub fn acquisition_tracking(present: bool, before_forget: bool) -> bool {
    present && before_forget
}
