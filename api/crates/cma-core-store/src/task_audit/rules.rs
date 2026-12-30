#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A configured audit selection may occupy at most 512 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures audit_selection_input_rule(bytes, allowed)))]
pub fn audit_selection_input(bytes: usize) -> bool {
    bytes <= 512
}

// Rule — A parsed timestamp is usable only if UTC formatting reproduces the supplied text.
#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures audit_timestamp_rule(seconds, supplied, rendered, selection)))]
pub fn audit_timestamp(seconds: u64, supplied: &str, rendered: &str) -> Option<u64> {
    if supplied == rendered {
        Some(seconds)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuditBounds {
    Invalid,
    NotStarted,
    Read { from: u64, through: u64 },
}

// Rule — Reject invalid configured ranges before selecting the inclusive admitted-at window.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures audit_bounds_rule(from, to, overdue_seconds, observed, bounds)))]
pub fn audit_bounds(
    from: u64,
    to: Option<u64>,
    overdue_seconds: u64,
    observed: u64,
) -> AuditBounds {
    let through = match to {
        Some(to) if to <= from => return AuditBounds::Invalid,
        Some(to) => to.min(observed),
        None => observed,
    };
    if overdue_seconds < 60 || overdue_seconds > 604_800 {
        return AuditBounds::Invalid;
    }
    if through < from {
        AuditBounds::NotStarted
    } else {
        AuditBounds::Read { from, through }
    }
}
