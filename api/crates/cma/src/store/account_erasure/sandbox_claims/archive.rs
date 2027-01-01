//! Interpret the decoded lifecycle and archive read at the erasure boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("archive_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(add =>
    ensures erasure_legacy_lifecycle_rule(has_lifecycle, add),
))]
pub fn needs_legacy_lifecycle(has_lifecycle: bool) -> bool {
    !has_lifecycle
}

#[cfg_attr(verus_keep_ghost, verus_spec(holds =>
    ensures erasure_archive_read_rule(result, holds),
))]
pub fn archive_read_holds<E>(result: Result<bool, E>) -> bool {
    !matches!(result, Ok(false))
}
