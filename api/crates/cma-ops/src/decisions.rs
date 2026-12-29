//! Checks between cluster observations, catalog admissions, and expiry effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u32 = 20;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SCAN_PAGES: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_TOKEN_BYTES: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures scan_page_rule(pages, allowed)))]
pub(crate) fn scan_can_continue(pages: usize) -> bool {
    pages < MAX_SCAN_PAGES
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures page_size_rule(entries, allowed)))]
pub(crate) fn page_size_allowed(entries: usize) -> bool {
    entries <= PAGE_SIZE as usize
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_rule(bytes, has_control, replayed, allowed)))]
pub(crate) fn continuation_allowed(bytes: usize, has_control: bool, replayed: bool) -> bool {
    bytes != 0 && bytes <= MAX_TOKEN_BYTES && !has_control && !replayed
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures effect_budget_rule(remaining_ns, budget_ns, allowed)))]
pub(crate) fn lease_covers_effect(remaining_ns: Option<u128>, budget_ns: u128) -> bool {
    match remaining_ns {
        Some(remaining) => remaining > budget_ns,
        None => false,
    }
}
