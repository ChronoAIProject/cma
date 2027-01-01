use cma_sandbox_ops::lifecycle_creation_refusal_rules::{
    lifecycle_creation_refusal, LifecycleAdmissionFailure, LifecycleCreationRefusal,
};
use cma_types::StoreError;
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_creation_refusal_rule(expected: u64, actual: u64, detail: String) {
    let conflict = StoreError::RevisionConflict { expected, actual };
    let malformed = StoreError::Malformed(detail);
    let admitted = lifecycle_creation_refusal(LifecycleAdmissionFailure::Store(&conflict));
    let invalid = lifecycle_creation_refusal(LifecycleAdmissionFailure::Store(&malformed));
    let paused = lifecycle_creation_refusal(LifecycleAdmissionFailure::AdmissionPaused);
    let home = lifecycle_creation_refusal(LifecycleAdmissionFailure::HomeCapacity);
    let stale = lifecycle_creation_refusal(LifecycleAdmissionFailure::StaleReleasedRuntime);
    let ghost exact = (match admitted {
        LifecycleCreationRefusal::Conflict(message) => message@ == "idempotency key was already used for a different lifecycle request"@,
        _ => false,
    }) && invalid is Unavailable && paused is AdmissionPaused && home is HomeCapacity && stale is Unavailable;
    assert(exact); // checks lifecycle_creation_refusal_rule with lifecycle_creation_refusal_client::check_lifecycle_creation_refusal_rule in lifecycle_validation::creation_refusal_keeps_store_revision_conflict_distinct
}

}
