//! Select the exact terminal receipt and qualify its stored HTTP code.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_receipt_rules_spec.rs");

use crate::lifecycle_authority_rules::{lifecycle_terminal_state, TerminalState};

/// Rule — A complete outcome retains its state and default status unless the original HTTP code is overridden.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_receipt_fields_rule(limit, error, agent, status_override, result)))]
pub fn lifecycle_receipt_fields(
    limit: bool,
    error: Option<&str>,
    agent: Option<&str>,
    status_override: Option<u16>,
) -> Option<(&'static str, u16)> {
    let (state, default_status) =
        match lifecycle_terminal_state(limit, error.is_some(), agent.is_some()) {
            TerminalState::Limit => ("failed", 429),
            TerminalState::Conflict => ("failed", 409),
            TerminalState::Ready => ("ready", 200),
            TerminalState::Incomplete => return None,
        };
    Some((
        state,
        match status_override {
            Some(code) => code,
            None => default_status,
        },
    ))
}

/// Rule — Accept exactly the status codes recognized by http 1.5.0, src/status.rs, StatusCode::from_u16.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_stored_status_rule(stored, result)))]
pub fn lifecycle_stored_status(stored: i32) -> Option<u16> {
    if stored >= 100 && stored <= 999 {
        Some(stored as u16)
    } else {
        None
    }
}

/// Rule — Only the original generic preparation failure on a failed row can enter diagnostics.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_preparation_lookup_rule(status, recorded, generic, result)))]
pub fn lifecycle_preparation_lookup(status: &str, recorded: Option<&str>, generic: &str) -> bool {
    match recorded {
        Some(message) => status == "failed" && message == generic,
        None => false,
    }
}
