#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_index_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexCheck {
    Match,
    Mismatch,
    VersionOutOfRange,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_check_rule(identity, revision, generation, observed_revision, observed_generation, pending, observed_pending, result)))]
pub fn check_index(
    identity: bool,
    revision: u64,
    generation: u64,
    observed_revision: Option<i64>,
    observed_generation: Option<i64>,
    pending: bool,
    observed_pending: Option<bool>,
) -> IndexCheck {
    if !identity {
        return IndexCheck::Mismatch;
    }
    if revision > i64::MAX as u64 {
        return IndexCheck::VersionOutOfRange;
    }
    if observed_revision != Some(revision as i64) {
        return IndexCheck::Mismatch;
    }
    if generation > i64::MAX as u64 {
        return IndexCheck::VersionOutOfRange;
    }
    if observed_generation != Some(generation as i64) || observed_pending != Some(pending) {
        return IndexCheck::Mismatch;
    }
    IndexCheck::Match
}
