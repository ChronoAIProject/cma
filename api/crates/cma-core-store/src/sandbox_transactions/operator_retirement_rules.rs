//! Decide whether a Sandbox has nothing left to settle before an operator retires it.

use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("operator_retirement_rules_spec.rs");

/// Rule — Only the expected record without other provider work may be retired here.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures operator_predecessor_clear_rule(unchanged, provision, reuse_cleanup, clear)))]
pub fn operator_predecessor_clear(unchanged: bool, provision: bool, reuse_cleanup: bool) -> bool {
    unchanged && !provision && !reuse_cleanup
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
    pub provisioning: bool,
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
    create.provisioning
        && matches!(create.kind, MajorOpKind::ProvisionSandbox)
        && matches!(create.phase, OpExecPhase::FencingRollback)
        && create.detached_authority
        && matches!(create.dispatch_operation, Some(id) if id == create.operation)
        && matches!(create.dispatch_origin, Some(fence) if fence >= 0 && fence as u64 == create.origin)
}

/// Rule — A running Create with a dispatch is refused unless its rollback adopted it.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures create_dispatch_clear_rule(in_flight, adopted_rollback, dispatched, clear)))]
pub fn create_dispatch_clear(in_flight: bool, adopted_rollback: bool, dispatched: bool) -> bool {
    !in_flight || adopted_rollback || !dispatched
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreateGuardFacts<'a> {
    pub guard: GuardEvidence<'a>,
    pub marker: MintMarker<'a>,
    pub in_flight: bool,
    pub managed_credential: bool,
    pub adopted_rollback: bool,
}

/// Rule — A minted credential must be settled, or an adopted rollback must still own it.
#[cfg_attr(verus_keep_ghost, verus_spec(clear => ensures create_guard_clear_rule(facts, clear)))]
pub fn create_guard_clear(facts: &CreateGuardFacts<'_>) -> bool {
    match &facts.guard {
        GuardEvidence::Refused => false,
        GuardEvidence::Missing => {
            matches!(facts.marker, MintMarker::Absent)
                && !(facts.in_flight && facts.managed_credential)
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
