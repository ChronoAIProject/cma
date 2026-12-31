//! Bound the retirement page and advance on its last scanned row.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementPageMode {
    Invalid,
    Empty,
    Scan,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_mode_rule(limit, maximum, cursor_current, buckets_empty, result)))]
pub fn retirement_page_mode(
    limit: u16,
    maximum: u16,
    cursor_current: bool,
    buckets_empty: bool,
) -> RetirementPageMode {
    if limit == 0 || limit > maximum || !cursor_current {
        RetirementPageMode::Invalid
    } else if buckets_empty {
        RetirementPageMode::Empty
    } else {
        RetirementPageMode::Scan
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetirementPageKey<'a> {
    StringId,
    After(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_key_rule(after, result)))]
pub fn retirement_page_key(after: Option<&str>) -> RetirementPageKey<'_> {
    match after {
        Some(after) => RetirementPageKey::After(after),
        None => RetirementPageKey::StringId,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_page_checkpoint_rule(scanned, limit, result)))]
pub fn retirement_page_checkpoint(scanned: u16, limit: u16) -> bool {
    scanned == limit
}
