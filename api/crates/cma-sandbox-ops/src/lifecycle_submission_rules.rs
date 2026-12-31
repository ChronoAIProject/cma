//! Project a durable Agent creation record into its original submission receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_submission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SubmissionOutcome {
    InFlight { id: String, status: String },
    Terminal { id: String, status: u16, body: Vec<u8> },
}

// Rule — Return the original terminal status and bytes if persisted, otherwise the exact in-flight phase. Both receipts retain the original operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_submission_outcome_rule(id, phase, terminal, result)))]
pub fn lifecycle_submission_outcome(
    id: String,
    phase: String,
    terminal: Option<(u16, Vec<u8>)>,
) -> SubmissionOutcome {
    match terminal {
        Some((status, body)) => SubmissionOutcome::Terminal { id, status, body },
        None => SubmissionOutcome::InFlight { id, status: phase },
    }
}

// RFC 9110 §15: 400 is the start of the client error class.
// Rule — A legacy terminal receipt uses the original ready label below HTTP 400 and failed otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_legacy_status_rule(status, result)))]
pub fn lifecycle_legacy_status(status: u16) -> &'static str {
    if status < 400 { "ready" } else { "failed" }
}
