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

// Rule — Only the driver's write-conflict code increments the conflict count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_conflict_code_rule(code, result)))]
pub fn write_conflict(code: Option<i32>) -> bool {
    code == Some(112)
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
