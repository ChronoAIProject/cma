//! Keep late Home evidence independent of the guarded progress write.

use cma_sandbox_domain::{
    lease::OpExecPhase, runtime_binding::RuntimeBinding, status::SandboxStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_home_save_rules_spec.rs");

/// The guarded write accepts the next revision of the same provisioning Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures cold_progress_postimage_result(sandbox, phase, revision, generation, next, status, next_revision, runtime, allowed),
))]
pub fn cold_progress_postimage_allowed(
    sandbox: &str,
    phase: OpExecPhase,
    revision: u64,
    generation: u64,
    next: &str,
    status: SandboxStatus,
    next_revision: u64,
    runtime: Option<&RuntimeBinding>,
) -> bool {
    matches!(phase, OpExecPhase::Executing)
        && sandbox == next
        && matches!(status, SandboxStatus::Provisioning)
        && revision.checked_add(1) == Some(next_revision)
        && match runtime {
            None => true,
            Some(binding) => {
                binding.provision_generation == Some(generation) && binding.valid_boot_id()
            }
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeProgressResult<T, E> {
    Applied(T),
    Unapplied(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeEvidenceSave<T, E, A> {
    Progress {
        result: HomeProgressResult<T, E>,
        acknowledgement: Option<A>,
    },
    Retention {
        progress: Result<T, E>,
        result: Result<Option<T>, E>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeEvidenceAction<T, E, A> {
    Finish(Result<T, E>),
    Retain {
        progress: Result<T, E>,
        acknowledgement: A,
    },
}

/// Route the original acknowledgement only after progress did not apply.
/// Its refusal outranks the original progress result.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures create_home_save_result(observed, action),
))]
pub fn create_home_save<T, E, A>(
    observed: HomeEvidenceSave<T, E, A>,
) -> HomeEvidenceAction<T, E, A> {
    match observed {
        HomeEvidenceSave::Progress {
            result: HomeProgressResult::Applied(outcome),
            ..
        } => HomeEvidenceAction::Finish(Ok(outcome)),
        HomeEvidenceSave::Progress {
            result: HomeProgressResult::Unapplied(progress),
            acknowledgement: Some(acknowledgement),
        } => HomeEvidenceAction::Retain {
            progress,
            acknowledgement,
        },
        HomeEvidenceSave::Progress {
            result: HomeProgressResult::Unapplied(progress),
            acknowledgement: None,
        }
        | HomeEvidenceSave::Retention {
            progress,
            result: Ok(None),
        } => HomeEvidenceAction::Finish(progress),
        HomeEvidenceSave::Retention {
            result: Ok(Some(superseded)),
            ..
        } => HomeEvidenceAction::Finish(Ok(superseded)),
        HomeEvidenceSave::Retention {
            result: Err(error), ..
        } => HomeEvidenceAction::Finish(Err(error)),
    }
}
