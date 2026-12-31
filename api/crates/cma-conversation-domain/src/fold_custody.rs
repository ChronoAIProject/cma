//! Limits on the working state of a log fold.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fold_custody_spec.rs");

/// The most rows that one unsegmented log can hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEGACY_LOG_ROWS: u64 = 10_128;

// Rule — A fold of an unsegmented log takes another row only below the size of one segment.
#[cfg_attr(verus_keep_ghost, verus_spec(room =>
    ensures legacy_room_rule(through, room),
))]
pub fn legacy_fold_has_room(through: u64) -> bool {
    through < MAX_LEGACY_LOG_ROWS
}

// Rule — A recording session with an ownership policy takes only an assembly that the same policy admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(accepts =>
    ensures admitted_assembly_rule(same_policy, accepts),
))]
pub fn accepts_admitted_assembly(same_policy: Option<bool>) -> bool {
    !matches!(same_policy, Some(false))
}
