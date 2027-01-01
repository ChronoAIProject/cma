//! Decide whether a Sandbox has nothing left to settle before an operator retires it.

#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::sandbox_operation::sandbox_operation_owns_work;
use cma_sandbox_domain::{
    lease::MajorOpKind, sandbox_operation::operation_owns_work, status::SandboxStatus, OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operator_retirement_rules_spec.rs");

/// Why the stored predecessor is not retired.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PredecessorRefusal<E> {
    Conflict,
    Unreadable(E),
}

/// Rule — Only the expected record without other provider work is retired. Its retirement action is read last, so a malformed one never replaces an earlier conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires operator_predecessor_answers(
        current, expected, same, provision, reuse_cleanup, retiring,
    ),
    ensures operator_predecessor_clear_rule(current, expected, same, provision, reuse_cleanup, retiring, result)
))]
pub fn operator_predecessor_clear<P, E>(
    current: P,
    expected: P,
    same: impl FnOnce(P, P) -> bool,
    provision: bool,
    reuse_cleanup: bool,
    retiring: impl FnOnce() -> Result<bool, E>,
) -> Result<(), PredecessorRefusal<E>> {
    if !same(current, expected) || provision || reuse_cleanup {
        return Err(PredecessorRefusal::Conflict);
    }
    match retiring() {
        Ok(false) => Ok(()),
        Ok(true) => Err(PredecessorRefusal::Conflict),
        Err(error) => Err(PredecessorRefusal::Unreadable(error)),
    }
}

/// Rule — Provisioning and claiming a prepared Sandbox are the two Create operations.
#[cfg_attr(verus_keep_ghost, verus_spec(creates => ensures creates_sandbox_rule(kind, creates)))]
pub fn creates_sandbox(kind: MajorOpKind) -> bool {
    matches!(
        kind,
        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
    )
}

/// The Create operation next to the dispatch that its row retains.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreateRollback<'a> {
    pub status: SandboxStatus,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub detached_authority: bool,
    pub dispatch_operation: Option<&'a str>,
    pub dispatch_origin: Option<i64>,
    pub operation: &'a str,
    pub origin: u64,
}

/// Rule — A rollback adopts only the allocation that this same Create dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(adopted => ensures adopted_create_rollback_rule(create, adopted)))]
pub fn adopted_create_rollback(create: &CreateRollback<'_>) -> bool {
    matches!(create.status, SandboxStatus::Provisioning)
        && matches!(create.kind, MajorOpKind::ProvisionSandbox)
        && matches!(create.phase, OpExecPhase::FencingRollback)
        && create.detached_authority
        && matches!(create.dispatch_operation, Some(id) if id == create.operation)
        && matches!(create.dispatch_origin, Some(fence) if fence >= 0 && fence as u64 == create.origin)
}

/// Rule — A running Create with either dispatch is refused unless its rollback adopted it.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures create_dispatch_clear_rule(status, kind, adopted_rollback, allocation_dispatch, home_dispatch, clear)))]
pub fn create_dispatch_clear(
    status: SandboxStatus,
    kind: MajorOpKind,
    adopted_rollback: bool,
    allocation_dispatch: bool,
    home_dispatch: bool,
) -> bool {
    !operation_owns_work(status, kind)
        || adopted_rollback
        || !(allocation_dispatch || home_dispatch)
}

/// Rule — Refuse an unadopted live dispatch before reading the guard, and carry the actual rollback adoption into the guard check.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures create_dispatch_plan_rule(create, allocation_dispatch, home_dispatch, plan)))]
pub fn create_dispatch_plan(
    create: &CreateRollback<'_>,
    allocation_dispatch: bool,
    home_dispatch: bool,
) -> Option<bool> {
    let adopted = adopted_create_rollback(create);
    if create_dispatch_clear(
        create.status,
        create.kind,
        adopted,
        allocation_dispatch,
        home_dispatch,
    ) {
        Some(adopted)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardEvidence<'a> {
    Missing,
    Refused,
    Stored {
        debt_key: &'a str,
        status: Option<&'a str>,
        prepared: bool,
    },
}

/// The guard key that the Sandbox row recorded when it dispatched a mint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintMarker<'a> {
    Absent,
    Key(&'a str),
    Invalid,
}

/// Who owns the credential that this Sandbox uses.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialOwner {
    Managed,
    ManagedConnection,
    Provided,
    Binding,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreateGuardFacts<'a> {
    pub guard: GuardEvidence<'a>,
    pub marker: MintMarker<'a>,
    pub status: SandboxStatus,
    pub kind: MajorOpKind,
    pub credential: CredentialOwner,
    pub adopted_rollback: bool,
}

/// Rule — A minted credential must be settled, or an adopted rollback must still own it.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures create_guard_clear_rule(facts, clear)))]
pub fn create_guard_clear(facts: &CreateGuardFacts<'_>) -> bool {
    match &facts.guard {
        GuardEvidence::Refused => false,
        GuardEvidence::Missing => {
            matches!(facts.marker, MintMarker::Absent)
                && !(operation_owns_work(facts.status, facts.kind)
                    && matches!(
                        facts.credential,
                        CredentialOwner::Managed | CredentialOwner::ManagedConnection
                    ))
        }
        GuardEvidence::Stored {
            debt_key,
            status,
            prepared,
        } => {
            let same_dispatch = match &facts.marker {
                MintMarker::Absent => !*prepared,
                MintMarker::Key(key) => *prepared && *key == *debt_key,
                MintMarker::Invalid => false,
            };
            match status {
                Some(status) => {
                    same_dispatch
                        && (*status == "settled"
                            || (*status == "guard_pending"
                                && (!*prepared || facts.adopted_rollback)))
                }
                None => false,
            }
        }
    }
}
