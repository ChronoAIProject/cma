//! Decisions shared by successful and failed Sandbox Create publication.

use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Return the next revision only for the selected, executing provisioning
/// parent and its generation-one credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_success_revision_result(sandbox, target, status, phase, generation, revision, result)))]
pub fn create_success_revision(
    sandbox: &str,
    target: &str,
    status: SandboxStatus,
    phase: OpExecPhase,
    generation: u64,
    revision: u64,
) -> Option<u64> {
    if sandbox != target
        || !matches!(status, SandboxStatus::Provisioning)
        || !matches!(phase, OpExecPhase::Executing)
        || generation != 1
    {
        return None;
    }
    revision.checked_add(1)
}

/// Select the public failure class and detail for the recorded rollback cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_failure_description_result(cause, result)))]
pub fn create_failure_description(cause: RollbackCause) -> (&'static str, &'static str) {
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
