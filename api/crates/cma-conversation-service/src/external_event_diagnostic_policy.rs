#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("external_event_diagnostic_policy_spec.rs");

// Rule — Record completed default phases and the total phase even when dropped.
#[cfg_attr(verus_keep_ghost, verus_spec(emit => ensures event_phase_emitted_rule(phase, completed, emit)))]
pub fn event_phase_emitted(phase: &str, completed: bool) -> bool {
    completed || phase == "total"
}

// Rule — The start line has no refusal reason. Later lines keep the exact recorded reason.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures event_phase_reason_rule(outcome, reason, label)))]
pub fn event_phase_reason<'a>(outcome: &str, reason: &'a str) -> &'a str {
    if outcome == "started" {
        "none"
    } else {
        reason
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventDiagnostic {
    Complete,
    NotFound,
    StoreUnavailable,
    LedgerRefused,
    Access(&'static str),
    AuthorityUnavailable,
    AuthorityRefused,
    InvalidInput,
    ModelMismatch,
}

// Rule — Preserve the original completion outcome and the exact redacted refusal reason.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures event_diagnostic_completion_rule(observed, out)))]
pub fn event_diagnostic_completion(observed: EventDiagnostic) -> (&'static str, &'static str) {
    match observed {
        EventDiagnostic::Complete => ("completed", "none"),
        EventDiagnostic::NotFound => ("error", "not_found"),
        EventDiagnostic::StoreUnavailable => ("error", "store_unavailable"),
        EventDiagnostic::LedgerRefused => ("error", "ledger_refusal"),
        EventDiagnostic::Access(reason) => ("error", reason),
        EventDiagnostic::AuthorityUnavailable => ("error", "authority_unavailable"),
        EventDiagnostic::AuthorityRefused => ("error", "authority_refusal"),
        EventDiagnostic::InvalidInput => ("error", "invalid_input"),
        EventDiagnostic::ModelMismatch => ("error", "model_mismatch"),
    }
}
