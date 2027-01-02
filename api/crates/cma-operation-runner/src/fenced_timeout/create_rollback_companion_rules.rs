//! Select the companion effects after a guarded Failed publication.

use super::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_rollback_companion_rules_spec.rs");

/// Persist the original typed rollback cause in the existing Failed payload.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures create_failure_payload_result(cause, failure),
))]
pub fn create_failure_payload(cause: RollbackCause) -> (&'static str, &'static str) {
    match cause {
        RollbackCause::Deadline => (
            "sandbox_create_timeout",
            "Sandbox creation did not complete",
        ),
        RollbackCause::EffectRefused => (
            "sandbox_create_refused",
            "Sandbox creation did not complete",
        ),
        RollbackCause::CreateCredentialExpiry => (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateFailedWrite {
    ConfirmReplay,
    Return(Confirmed<()>),
    VerifyHome { fail_cold_workspace: bool },
}

/// Only the transaction that applied the parent failure can write companions.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures create_failed_write_result(observed, kind, plan),
))]
pub fn create_failed_write(observed: Confirmed<()>, kind: MajorOpKind) -> CreateFailedWrite {
    match observed {
        Confirmed::Replayed(()) => CreateFailedWrite::ConfirmReplay,
        Confirmed::Applied(()) => CreateFailedWrite::VerifyHome {
            fail_cold_workspace: matches!(kind, MajorOpKind::ProvisionSandbox),
        },
        other => CreateFailedWrite::Return(other),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateFailedChild<S, E> {
    Startup(S),
    WorkspaceEvent(E),
    None,
}

/// An admitted startup is settled under its original witness before debts.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures create_failed_child_result(startup, workspace_failure, plan),
))]
pub fn create_failed_child<S, E>(
    startup: Option<S>,
    workspace_failure: Option<E>,
) -> CreateFailedChild<S, E> {
    match (startup, workspace_failure) {
        (Some(startup), _) => CreateFailedChild::Startup(startup),
        (None, Some(event)) => CreateFailedChild::WorkspaceEvent(event),
        (None, None) => CreateFailedChild::None,
    }
}
