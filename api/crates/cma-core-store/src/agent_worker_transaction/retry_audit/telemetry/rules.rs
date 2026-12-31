//! Fixed metric labels of the retry audit; no Agent identity or failure text reaches a label.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How one transaction attempt verified the retained history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadDecision {
    FlagDisabled,
    CohortExcluded,
    FullRequired,
    AuditDue,
    Proof,
    ProofFallback,
    ProofError,
    ConflictReuse,
    MarkerConflict,
}

/// The outcome of one due audit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    CompletedFull,
    SkippedProof,
    SkippedConflictReuse,
}

/// The worker step that reads the history. Only a capacity settlement counts its own reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerStep<'a> {
    CapacitySettlement(&'a str),
    Other(&'a str),
}

/// The position that a stored log proof covers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofPosition {
    pub head_seq: u64,
    pub revision: u64,
}

// Rule — Give every read decision its own fixed label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decision_label_rule(decision, result)))]
pub fn decision_label(decision: ReadDecision) -> &'static str {
    match decision {
        ReadDecision::FlagDisabled => "flag_disabled",
        ReadDecision::CohortExcluded => "cohort_excluded",
        ReadDecision::FullRequired => "full_required",
        ReadDecision::AuditDue => "audit_due",
        ReadDecision::Proof => "proof",
        ReadDecision::ProofFallback => "proof_fallback",
        ReadDecision::ProofError => "proof_error",
        ReadDecision::ConflictReuse => "conflict_reuse",
        ReadDecision::MarkerConflict => "marker_conflict",
    }
}

// Rule — Give every audit outcome its own fixed label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outcome_label_rule(outcome, result)))]
pub fn outcome_label(outcome: Verification) -> &'static str {
    match outcome {
        Verification::CompletedFull => "completed_full",
        Verification::SkippedProof => "skipped_proof",
        Verification::SkippedConflictReuse => "skipped_conflict_reuse",
    }
}

// Rule — Name the switch and the cohort of one close retry, in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures close_labels_rule(enabled, selected, result)))]
pub fn close_labels(enabled: bool, selected: bool) -> (&'static str, &'static str) {
    let mode = if enabled { "on" } else { "off" };
    let cohort = if selected { "included" } else { "excluded" };
    (mode, cohort)
}

// Rule — Only a capacity settlement counts its reads, under its own step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_step_rule(step, result)))]
pub fn settlement_step(step: WorkerStep<'_>) -> Option<&str> {
    match step {
        WorkerStep::CapacitySettlement(name) => Some(name),
        WorkerStep::Other(_) => None,
    }
}

// Rule — Name the step of every reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures step_name_rule(step, result)))]
pub fn step_name(step: WorkerStep<'_>) -> &str {
    match step {
        WorkerStep::CapacitySettlement(name) | WorkerStep::Other(name) => name,
    }
}

// Rule — A refused proof is missing, has an unsupported format, covers another position, or is untrusted at the same position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fallback_reason_rule(stored, proof, current, result)))]
pub fn fallback_reason<V>(
    stored: Option<&V>,
    proof: Option<ProofPosition>,
    current: ProofPosition,
) -> &'static str {
    match proof {
        None if stored.is_some() => "unsupported",
        None => "missing",
        Some(proof) if proof.head_seq != current.head_seq || proof.revision != current.revision => {
            "stale"
        }
        Some(_) => "untrusted",
    }
}
