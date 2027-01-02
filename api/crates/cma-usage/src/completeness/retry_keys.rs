#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_keys_spec.rs");

/// Locate the end of the prefix after removing its trailing slash bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_stem_rule(prefix, result)))]
pub fn retry_stem_end(prefix: &[u8]) -> usize {
    let mut end = prefix.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= prefix.len(),
            forall|i: int| end <= i < prefix.len() ==> #[trigger] prefix@[i] == b'/',
        decreases end,
    ))]
    while end > 0 && prefix[end - 1] == b'/' {
        end -= 1;
    }
    end
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_minute_rule(minute, result)))]
pub fn signed_minute(minute: u64) -> Option<i64> {
    if minute > i64::MAX as u64 {
        return None;
    }
    Some(minute as i64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_minute_rule(stored, result)))]
pub fn decoded_minute(stored: Option<i64>) -> Option<u64> {
    let minute = stored?;
    if minute < 0 {
        return None;
    }
    Some(minute as u64)
}

/// The scheduled delay comes from `outcome_write` and is between 60 and 3600 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires 60 <= delay <= 3600,
    ensures retry_due_rule(now, delay, result)
))]
pub fn retry_due_at(now: i64, delay: i64) -> (i64, bool) {
    let due = now as i128 + delay as i128 * 1000;
    if due > i64::MAX as i128 {
        ((due - 18_446_744_073_709_551_616_i128) as i64, true)
    } else {
        (due as i64, false)
    }
}
