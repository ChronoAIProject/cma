#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Suffix {
    pub after: u64,
    pub through: u64,
    pub bytes: usize,
}

// Rule — A trusted or segmented head may read exactly the last 200 rows under the 4 MiB cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_suffix_rule(enabled, verified_prefix, segmented, last, result)))]
pub fn suffix(enabled: bool, verified_prefix: bool, segmented: bool, last: u64) -> Option<Suffix> {
    if enabled && (verified_prefix || segmented) && last > 200 {
        Some(Suffix {
            after: last - 200,
            through: last,
            bytes: 4 * 1024 * 1024,
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Projection<T> {
    Complete(T),
    ReadPrefix(u64),
}

// Rule — Only a suffix with a proved reset can replace the complete history read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_fallback_rule(pending, last, result)))]
pub fn projection<T>(pending: Option<T>, last: u64) -> Projection<T> {
    match pending {
        Some(pending) => Projection::Complete(pending),
        None => Projection::ReadPrefix(last),
    }
}
