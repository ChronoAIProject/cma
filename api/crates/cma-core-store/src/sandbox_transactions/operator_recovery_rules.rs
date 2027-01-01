//! Decide whether an older operator admission is proved, before its retirement is completed.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operator_recovery_rules_spec.rs");

/// What the worker does next with the stored retirement of its target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryStep {
    Conflict,
    Replay,
    Prepare,
}

/// Rule — Only a retirement under the target's own operation and fence goes on. A sealed one is replayed and an unsealed one is prepared.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures operator_recovery_step_rule(lease, operation, write_fence, sealed, step)))]
pub fn operator_recovery_step(
    lease: Option<(MajorOpKind, &str, u64)>,
    operation: &str,
    write_fence: u64,
    sealed: bool,
) -> RecoveryStep {
    match lease {
        Some((MajorOpKind::RetireSandbox, held, fence))
            if held == operation && fence == write_fence =>
        {
            if sealed {
                RecoveryStep::Replay
            } else {
                RecoveryStep::Prepare
            }
        }
        _ => RecoveryStep::Conflict,
    }
}

/// The stored admission beside the parent and the lease that it belongs to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OperatorAdmission<'a> {
    pub status: SandboxStatus,
    pub revision: u64,
    pub predecessor_revision: u64,
    /// The operation ID that this predecessor gives.
    pub derived_operation: &'a str,
    pub admitted_operation: &'a str,
    pub admitted_fence: u64,
    pub lease_operation: &'a str,
    pub lease_fence: u64,
    pub expected_debts: bool,
    pub no_effect_proofs: bool,
}

/// Rule — The admission is proved only when the parent is retiring one revision after its predecessor, the predecessor gives the admitted operation, the lease holds that operation and fence, and no seal evidence was written.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures operator_admission_rule(facts, proved)))]
pub fn operator_admission_is_proved(facts: &OperatorAdmission<'_>) -> bool {
    matches!(facts.status, SandboxStatus::Retiring)
        && facts.predecessor_revision.checked_add(1) == Some(facts.revision)
        && facts.derived_operation == facts.admitted_operation
        && facts.admitted_operation == facts.lease_operation
        && facts.admitted_fence == facts.lease_fence
        && !facts.expected_debts
        && !facts.no_effect_proofs
}

/// Rule — The original request must be admitted again and give the whole stored lease. A request that is not admitted is compared with nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(restored =>
    requires
        admitted matches Some(lease) ==> same.requires((lease, stored)) && one_comparison(same, lease, stored),
    ensures original_lease_rule(admitted, stored, same, restored)
))]
pub fn original_lease_is_restored<L>(
    admitted: Option<&L>,
    stored: &L,
    same: impl FnOnce(&L, &L) -> bool,
) -> bool {
    match admitted {
        Some(lease) => same(lease, stored),
        None => false,
    }
}

/// Rule — The recorded event must name this Sandbox and its change from the predecessor's status to retiring.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures admission_event_rule(event_sandbox, change, sandbox, predecessor, proved)))]
pub fn admission_event_is_proved(
    event_sandbox: &str,
    change: Option<(SandboxStatus, SandboxStatus)>,
    sandbox: &str,
    predecessor: SandboxStatus,
) -> bool {
    match change {
        Some((from, SandboxStatus::Retiring)) => {
            event_sandbox == sandbox && from as u8 == predecessor as u8
        }
        _ => false,
    }
}
