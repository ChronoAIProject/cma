//! Grant retry scheduling before each document transaction.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_quota_spec.rs");

/// Rule — Delay each grant retry by 10, 20, 40 or 80 ms plus the low nibble of the rotated seed.
/// The initial attempt has no delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_retry_delay_result(attempt, seed, result)))]
pub fn grant_retry_delay(attempt: u32, seed: u64) -> Option<u64> {
    let (base, raised, upper_divisor) = match attempt {
        1 => (10, (seed % 8) * 2, 9_223_372_036_854_775_808u64),
        2 => (20, (seed % 4) * 4, 4_611_686_018_427_387_904u64),
        3 => (40, (seed % 2) * 8, 2_305_843_009_213_693_952u64),
        4 => (80, 0, 1_152_921_504_606_846_976u64),
        _ => return None,
    };
    let wrapped = seed / upper_divisor;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(upper_divisor == grant_retry_divisor(attempt));
        assert(raised as int == (seed as int % (16int / grant_retry_scale(attempt))) * grant_retry_scale(attempt));
        assert(0 <= wrapped < 16);
    }
    Some(base + raised + wrapped)
}
