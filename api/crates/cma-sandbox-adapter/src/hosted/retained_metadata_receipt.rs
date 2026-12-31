//! Decide whether a scope-refused frame can have an empty retained receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_metadata_receipt_spec.rs");

// The caller has already checked the retained wire stream and cursor.
// A missing, non-string or invalid session ID arrives as an empty string.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures empty_receipt_rule(
    method, has_id, has_result, has_error, active, actual, kind, result
)))]
pub fn allows_empty_receipt(
    method: &str,
    has_id: bool,
    has_result: bool,
    has_error: bool,
    active: &str,
    actual: &str,
    kind: &str,
) -> bool {
    method == "session/update"
        && !has_id
        && !has_result
        && !has_error
        && actual != ""
        && actual != active
        && retained_metadata_kind_allowed(kind)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_metadata_kind_rule(kind, allowed)))]
pub fn retained_metadata_kind_allowed(kind: &str) -> bool {
    kind == "session_info_update" || kind == "usage_update"
}
