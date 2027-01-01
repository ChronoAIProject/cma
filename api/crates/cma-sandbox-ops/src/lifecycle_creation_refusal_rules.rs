//! Preserve the original lifecycle admission refusal and Store conflict message.

use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_creation_refusal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum LifecycleAdmissionFailure<'a> {
    AdmissionPaused,
    HomeCapacity,
    StaleReleasedRuntime,
    Store(&'a StoreError),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleCreationRefusal {
    AdmissionPaused,
    HomeCapacity,
    Conflict(&'static str),
    Unavailable,
}

// Rule — Only a durable revision conflict yields the idempotency refusal. Keep admission pause and Home capacity distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_creation_refusal_rule(failure, result)))]
pub fn lifecycle_creation_refusal(
    failure: LifecycleAdmissionFailure<'_>,
) -> LifecycleCreationRefusal {
    match failure {
        LifecycleAdmissionFailure::AdmissionPaused => LifecycleCreationRefusal::AdmissionPaused,
        LifecycleAdmissionFailure::HomeCapacity => LifecycleCreationRefusal::HomeCapacity,
        LifecycleAdmissionFailure::Store(StoreError::RevisionConflict { .. }) => {
            LifecycleCreationRefusal::Conflict(
                "idempotency key was already used for a different lifecycle request",
            )
        }
        LifecycleAdmissionFailure::StaleReleasedRuntime
        | LifecycleAdmissionFailure::Store(
            StoreError::Unavailable(_)
            | StoreError::Malformed(_)
            | StoreError::ReferenceUnavailable(_),
        ) => LifecycleCreationRefusal::Unavailable,
    }
}
