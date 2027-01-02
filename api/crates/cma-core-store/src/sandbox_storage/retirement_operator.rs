//! Read the exact original evidence for a legacy operator retirement seal.

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_operator_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorRetirementRead<T, E> {
    Missing,
    Found(T),
    Failed(E),
}

/// Rule — Preserve the first missing row, found row or original read failure.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures operator_retirement_read_rule(observed, read)))]
pub fn operator_retirement_read<T, E>(
    observed: Result<Option<T>, E>,
) -> OperatorRetirementRead<T, E> {
    match observed {
        Ok(None) => OperatorRetirementRead::Missing,
        Ok(Some(row)) => OperatorRetirementRead::Found(row),
        Err(error) => OperatorRetirementRead::Failed(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorSealRoute<L> {
    Conflict,
    ReadSeal(L),
    Recover(L),
}

/// Rule — Only the exact current Retire operation and write fence can read or restore its seal.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures operator_seal_route_rule(current, operation, write_fence, has_seal, route)))]
pub fn operator_seal_route<L>(
    current: Option<(L, LeaseObservation<'_>)>,
    operation: &str,
    write_fence: u64,
    has_seal: bool,
) -> OperatorSealRoute<L> {
    match current {
        Some((lease, observed))
            if matches!(observed.kind, MajorOpKind::RetireSandbox)
                && observed.id == operation
                && observed.fence == write_fence =>
        {
            if has_seal {
                OperatorSealRoute::ReadSeal(lease)
            } else {
                OperatorSealRoute::Recover(lease)
            }
        }
        _ => OperatorSealRoute::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OperatorAdmissionEvidence<'a> {
    pub status: SandboxStatus,
    pub predecessor_revision: u64,
    pub current_revision: u64,
    pub original_operation: &'a str,
    pub admission_operation: &'a str,
    pub lease_operation: &'a str,
    pub admission_fence: u64,
    pub lease_fence: u64,
    pub has_expected_debts: bool,
    pub has_no_effect_proofs: bool,
}

/// Rule — Accept only the exact unsealed successor of the durably recorded predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operator_unsealed_admission_rule(evidence, valid)))]
pub fn operator_unsealed_admission(evidence: OperatorAdmissionEvidence<'_>) -> bool {
    matches!(evidence.status, SandboxStatus::Retiring)
        && evidence.predecessor_revision.checked_add(1) == Some(evidence.current_revision)
        && evidence.original_operation == evidence.admission_operation
        && evidence.admission_operation == evidence.lease_operation
        && evidence.admission_fence == evidence.lease_fence
        && !evidence.has_expected_debts
        && !evidence.has_no_effect_proofs
}

/// Rule — Recover the original admission time from the stored deadline and the original budget.
#[cfg_attr(verus_keep_ghost, verus_spec(at => ensures operator_admitted_at_rule(deadline, budget, at)))]
pub fn operator_admitted_at(deadline: i64, budget: i64) -> Option<i64> {
    deadline.checked_sub(budget)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorRebuiltLease {
    Refused,
    Replay,
    Seal { exact: bool },
}

/// Rule — Recovery must re-admit the exact stored lease. A refused or replayed admission cannot seal.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures operator_rebuilt_lease_matches_rule(rebuilt, matches)))]
pub fn operator_rebuilt_lease_matches(rebuilt: OperatorRebuiltLease) -> bool {
    match rebuilt {
        OperatorRebuiltLease::Seal { exact } => exact,
        _ => false,
    }
}

/// Rule — Accept only the same Sandbox's original transition from its predecessor into Retiring.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures operator_admission_event_matches_rule(sandbox, original, change, predecessor, matches)))]
pub fn operator_admission_event_matches(
    sandbox: &str,
    original: &str,
    change: Option<(SandboxStatus, SandboxStatus)>,
    predecessor: SandboxStatus,
) -> bool {
    sandbox == original
        && matches!(change, Some((from, SandboxStatus::Retiring)) if from as u8 == predecessor as u8)
}
