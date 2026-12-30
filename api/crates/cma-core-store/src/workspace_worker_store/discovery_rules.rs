//! Page admission and continuation for Workspace work discovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures workspace_page_limit_rule(limit, maximum, valid)))]
pub fn valid_page_limit(limit: u16, maximum: u16) -> bool {
    limit != 0 && limit <= maximum
}

/// The current row supplies the next cursor only when it fills the page.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures workspace_page_continuation_rule(earlier, limit, last)))]
pub fn fills_workspace_page(earlier: usize, limit: u16) -> bool {
    limit != 0 && earlier == (limit - 1) as usize
}
