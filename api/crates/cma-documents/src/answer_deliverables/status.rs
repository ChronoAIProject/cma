//! Classify observed Answer Deliverable outcomes for status and file reads.

use super::{DeliverableError, DeliverableRuntimeRefusal};
use crate::{
    deliverable_path_policy::deliverable_fallback,
    deliverable_read_target::deliverable_receipt_path_agrees,
    deliverable_reference::DeliverableStatus,
    deliverable_status::{deliverable_read_status, ObservedDeliverableFailure},
    document_artifacts::DocumentError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_spec.rs");

/// A caller can read a resource only through the configured port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_read_port_result(port, result)))]
pub fn deliverable_read_port<T, A, R, F>(
    port: Option<T>,
) -> Result<T, DeliverableError<A, R, F>> {
    port.ok_or(DeliverableError::Unavailable)
}

/// A file reader must return a receipt for the exact requested path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_file_target_result(requested, received, result)))]
pub fn deliverable_file_target<A, R, F>(
    requested: &str,
    received: &str,
) -> Result<(), DeliverableError<A, R, F>> {
    if deliverable_receipt_path_agrees(requested, received) {
        Ok(())
    } else {
        Err(DeliverableError::Invalid)
    }
}

/// Preserve the runtime refusal when it reaches the deliverable service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_runtime_refusal_result(refusal, result)))]
pub fn deliverable_runtime_refusal<A, R, F>(
    refusal: DeliverableRuntimeRefusal,
) -> DeliverableError<A, R, F> {
    match refusal {
        DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable,
        DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        match observed {
            Err(DeliverableError::File(error)) => file_failure.requires((error,))
                && crate::agent_artifact_authority::unique_artifact_observation_at(file_failure, error),
            Err(DeliverableError::Artifact(error)) => artifact_refused.requires((error,))
                && crate::agent_artifact_authority::unique_artifact_observation_at(artifact_refused, error),
            _ => true,
        },
    ensures deliverable_service_status_result(observed, file_failure, artifact_refused, result)
))]
pub fn deliverable_service_status<'a, A, R, F, File, Artifact>(
    observed: &'a Result<DeliverableStatus, DeliverableError<A, R, F>>,
    file_failure: File,
    artifact_refused: Artifact,
) -> DeliverableStatus
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
    Artifact: FnOnce(&'a R) -> bool,
{
    match observed {
        Ok(status) => *status,
        Err(DeliverableError::Changed) => DeliverableStatus::Changed,
        Err(DeliverableError::File(error)) => deliverable_read_status(Err(file_failure(error))),
        Err(DeliverableError::Document(DocumentError::NotFound)) => DeliverableStatus::Denied,
        Err(DeliverableError::Artifact(error)) => {
            if artifact_refused(error) {
                DeliverableStatus::Denied
            } else {
                DeliverableStatus::Unavailable
            }
        }
        Err(_) => DeliverableStatus::Unavailable,
    }
}

/// Only a missing relative file can retry inside the worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match first {
        Err(DeliverableError::File(error))
            => classify.requires((error,))
                && crate::agent_artifact_authority::unique_artifact_observation_at(classify, error),
        _ => true,
    },
    ensures runtime_file_fallback_result(first, relative@, prefix, classify, result)
))]
pub fn runtime_file_fallback<'a, T, A, R, F, File>(
    first: &'a Result<T, DeliverableError<A, R, F>>,
    relative: &[u8],
    prefix: &[u8],
    classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match first {
        Err(DeliverableError::File(error)) => {
            let missing = matches!(classify(error), ObservedDeliverableFailure::FileMissing);
            deliverable_fallback(relative, Some(prefix), missing)
        }
        _ => false,
    }
}

/// A bounded read reports changed content when the file outgrows its retained size.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match observed {
        DeliverableError::File(error)
            => classify.requires((error,))
                && crate::agent_artifact_authority::unique_artifact_observation_at(classify, error),
        _ => true,
    },
    ensures retained_file_read_changed_result(observed, classify, result)
))]
pub fn retained_file_read_changed<'a, A, R, F, File>(
    observed: &'a DeliverableError<A, R, F>,
    classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match observed {
        DeliverableError::File(error) => {
            matches!(classify(error), ObservedDeliverableFailure::FileTooLarge)
        }
        _ => false,
    }
}
