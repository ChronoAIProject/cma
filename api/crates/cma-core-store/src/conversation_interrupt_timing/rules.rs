#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    FleetLog,
    AgentWrites,
    PlatformGuard,
    Adoption,
    Backoff,
    MemberAdmission,
    Transaction,
    Reconciliation,
}

// Rule — Count a new attempt only when backoff returns to member admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_attempt_rule(previous, next, result)))]
pub fn retry_attempt(previous: Stage, next: Stage) -> bool {
    matches!((previous, next), (Stage::Backoff, Stage::MemberAdmission))
}

// MongoDB r8.0.0, src/mongo/base/error_codes.yml: WriteConflict is 112.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MONGODB_WRITE_CONFLICT: i32 = 112;

// Rule — Only the driver's write-conflict code increments the conflict count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_conflict_code_rule(code, result)))]
pub fn write_conflict(code: Option<i32>) -> bool {
    code == Some(MONGODB_WRITE_CONFLICT)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Record {
    Skip,
    Committed,
    Uncommitted,
}

// Rule — Record every failed or cancelled bind and successful binds taking at least 100 ms.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_record_rule(committed, elapsed_ms, result)))]
pub fn record(committed: bool, elapsed_ms: u128) -> Record {
    if !committed {
        Record::Uncommitted
    } else if elapsed_ms >= 100 {
        Record::Committed
    } else {
        Record::Skip
    }
}

// Rule — A fenced interrupt with a claim gets interrupt admission and times that exact claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_admission_rule(claim, fenced_interrupt, result)))]
pub fn write_admission<T: Copy>(
    claim: Option<T>,
    fenced_interrupt: bool,
) -> (&'static str, Option<T>) {
    match (claim, fenced_interrupt) {
        (Some(claim), true) => ("agent_interrupt", Some(claim)),
        _ => ("agent_conversation", None),
    }
}

// Rule — A bound interrupt is committed. A conflict, a sequence conflict and an unavailable store keep their names. Every other error has failed.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures interrupt_outcome_rule(bound, outcome)))]
pub fn finished_outcome(
    bound: Result<(), crate::store_error_name::StoreErrorName>,
) -> &'static str {
    match bound {
        Ok(()) => "committed",
        Err(crate::store_error_name::StoreErrorName::Conflict) => "conflict",
        Err(crate::store_error_name::StoreErrorName::SequenceConflict) => "sequence_conflict",
        Err(crate::store_error_name::StoreErrorName::Unavailable) => "unavailable",
        Err(_) => "failed",
    }
}
