//! Validate retirement request coordinates and advance terminal Agent custody.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetirementPublication {
    Pending,
    Retired { purge_after: String },
    StaleFence,
    Superseded,
}

// Rule — Only a retired Sandbox supplies the exact original purge time.
#[cfg_attr(verus_keep_ghost, verus_spec(purge => ensures retired_purge_time_rule(publication, &purge)))]
pub fn retired_purge_time(publication: RetirementPublication) -> Option<String> {
    match publication {
        RetirementPublication::Retired { purge_after } => Some(purge_after),
        RetirementPublication::Pending
        | RetirementPublication::StaleFence
        | RetirementPublication::Superseded => None,
    }
}

// Rule — A retirement identity occupies 1 to 512 UTF-8 bytes and has no outer whitespace or control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_identity_field_rule(bytes, trimmed, control, result)))]
pub fn retirement_identity_field(bytes: usize, trimmed: bool, control: bool) -> bool {
    bytes > 0 && bytes <= 512 && trimmed && !control
}

// Rule — A retirement request carries a valid Sandbox, owner, operation and member plus a nonnegative timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_request_allowed_rule(now_ms, sandbox, owner, operation, member, result)))]
pub fn retirement_request_allowed(
    now_ms: i64,
    sandbox: bool,
    owner: bool,
    operation: bool,
    member: bool,
) -> bool {
    now_ms >= 0 && sandbox && owner && operation && member
}

// Rule — Terminal work advances one past both the retained and held fences, or refuses overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_work_fence_rule(retained, held, result)))]
pub fn terminal_work_fence(retained: u64, held: u64) -> Option<u64> {
    retained.max(held).checked_add(1)
}
