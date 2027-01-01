#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_cursors_spec.rs");

// formal: core — Project the first cursor requirement into the existing startup error. | config::usage_cursors::cursor_refusal
pub fn validate(signed: bool, snapshot: bool, strict: bool) -> Result<(), String> {
    match cursor_refusal(signed, snapshot, strict) {
        Some(reason) => Err(reason.to_owned()),
        None => Ok(()),
    }
}

// Rule — Signing is required for either cursor mode, with snapshot refusal first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_rule(signed, snapshot, strict, result)))]
pub fn cursor_refusal(signed: bool, snapshot: bool, strict: bool) -> Option<&'static str> {
    if snapshot && !signed {
        Some("CHRONO_USAGE_SNAPSHOT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED")
    } else if strict && !signed {
        Some("CHRONO_USAGE_STRICT_CURSORS_ENABLED requires CHRONO_USAGE_SIGNED_CURSORS_ENABLED")
    } else {
        None
    }
}
