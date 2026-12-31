#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("http_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OrnnStatus {
    Success,
    Absent,
    Unavailable,
    Invalid,
}

// HTTP status numbers and class bounds follow http 1.5.0 src/status.rs.
// Rule — Preserve Ornn's success, absent reference, temporary unavailability and invalid response classes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_status_rule(code, result)))]
pub fn ornn_status(code: u16) -> OrnnStatus {
    if code >= 200 && code < 300 {
        OrnnStatus::Success
    } else if code == 403 || code == 404 {
        OrnnStatus::Absent
    } else if code == 401 || code == 408 || code == 429 || (code >= 500 && code < 600) {
        OrnnStatus::Unavailable
    } else {
        OrnnStatus::Invalid
    }
}
