//! A complete log audit can quarantine only its own qualified failures.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::store_error_name::StoreErrorName;

#[cfg(verus_keep_ghost)]
include!("complete_scan_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IntegrityFailurePolicy {
    Quarantine,
    ReportOnly,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditStage {
    TrustedPrefix,
    Structural { visitor_failed: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Failure {
    Corrupt,
    Conflict,
    Capacity,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(quarantine => ensures complete_scan_quarantine_rule(
    policy, failure, stage, quarantine,
)))]
pub fn quarantine_action(
    policy: IntegrityFailurePolicy,
    failure: Failure,
    stage: AuditStage,
) -> bool {
    if !matches!(policy, IntegrityFailurePolicy::Quarantine) {
        return false;
    }
    match stage {
        AuditStage::TrustedPrefix => matches!(failure, Failure::Corrupt),
        AuditStage::Structural { visitor_failed } => {
            !visitor_failed && !matches!(failure, Failure::Other)
        }
    }
}

/// Rule — Corruption, a sequence conflict and a full log keep their own class. Every other Store error and every driver error is one other failure.
#[cfg_attr(verus_keep_ghost, verus_spec(failure => ensures complete_scan_failure_rule(error, failure)))]
pub fn named_failure(error: Option<StoreErrorName>) -> Failure {
    match error {
        Some(StoreErrorName::Corrupt) => Failure::Corrupt,
        Some(StoreErrorName::SequenceConflict) => Failure::Conflict,
        Some(StoreErrorName::AgentLogCapacityExceeded) => Failure::Capacity,
        _ => Failure::Other,
    }
}
