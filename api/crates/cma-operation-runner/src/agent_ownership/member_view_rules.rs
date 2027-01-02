//! Decide which rows a read-only observation of members and Sandbox owners may show.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("member_view_rules_spec.rs");

/// Rule — A read may use the exact configured membership source. An absent source refuses the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_observation_source_result(source, result)))]
pub fn member_observation_source<T>(source: Option<T>) -> Result<T, ()> {
    match source {
        Some(source) => Ok(source),
        None => Err(()),
    }
}

/// Rule — An observation accepts only a present, bounded name without control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observed_name_result(length, max, has_control, valid)))]
pub fn observed_name_is_valid(length: usize, max: usize, has_control: bool) -> bool {
    length > 0 && length <= max && !has_control
}

/// Rule — A member page takes rows only below its limit. The next row marks it as truncated.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures full_page_result(taken, limit, full)))]
pub fn page_is_full(taken: usize, limit: usize) -> bool {
    taken >= limit
}

/// Rule — A binding check passes only if every named member has one live row and each of these rows is readable.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures live_pair_result(found, readable, named, live)))]
pub fn named_members_are_live(found: usize, readable: usize, named: usize) -> bool {
    found == named && readable == found
}

/// Rule — An owner row counts only for a requested Sandbox and only once.
#[cfg_attr(verus_keep_ghost, verus_spec(counts => ensures owner_row_result(requested, repeated, counts)))]
pub fn owner_row_counts(requested: bool, repeated: bool) -> bool {
    requested && !repeated
}

/// Rule — A binding check reads the store only for two valid member names.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures both_names_result(sender, recipient, holds)))]
pub fn both_names_are_valid(sender: bool, recipient: bool) -> bool {
    sender && recipient
}

/// Rule — An owner row is shown only for a requested Sandbox, only once and only with a valid owner name.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures observed_owner_result(requested, repeated, named, holds)))]
pub fn observed_owner_counts(requested: bool, repeated: bool, named: bool) -> bool {
    owner_row_counts(requested, repeated) && named
}
