//! Status classification for relay recovery telemetry.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_diagnostic_policy_spec.rs");

// RFC 9110, section 15.3, Successful 2xx.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_START: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_END: u16 = 300;

// Rule — Missing status starts recovery. The entire HTTP 2xx class recovers, and every other received status refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures relay_recovery_outcome_rule(status, outcome)))]
pub fn relay_recovery_outcome(status: Option<u16>) -> &'static str {
    match status {
        None => "started",
        Some(code) if HTTP_SUCCESS_START <= code && code < HTTP_SUCCESS_END => "recovered",
        Some(_) => "refused",
    }
}
