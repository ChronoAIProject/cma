use cma_operation_runner::agent_ownership::cleanup_pacing::{
    handoff_retry_evidence, BackgroundHandoffError,
};
use cma_operation_runner::receiver::{require_retryable, HandoffFailure};
use cma_sandbox_domain::ownership::OwnershipError;
use vstd::prelude::*;

verus! {

pub fn check_handoff_retry_evidence_preserves_source(source: BackgroundHandoffError) {
    let ghost original = source;
    let (failure, read_policy) = handoff_retry_evidence(source);
    match failure {
        HandoffFailure::ReceiverUnavailable(detail) => {
            assert(original == BackgroundHandoffError::ReceiverUnavailable(detail));
            assert(!read_policy);
        }
        HandoffFailure::Ownership(error) => {
            assert(original == BackgroundHandoffError::Ownership(error));
            assert(read_policy ==> (error is Unavailable));
        }
    }
}

pub fn check_handoff_retry_evidence() {
    let detail = "release".to_string();
    let ghost expected = OwnershipError::Unavailable(detail);
    let (release, read_policy) =
        handoff_retry_evidence(BackgroundHandoffError::Ownership(OwnershipError::Unavailable(detail)));
    assert(read_policy); // checks handoff_retry_evidence_result with check_handoff_retry_evidence in receiver_containment::only_unavailable_release_samples_the_policy
    let accepted = require_retryable(release, read_policy);
    assert(accepted == Ok(expected));
    let reason = "receiver".to_string();
    let ghost expected = OwnershipError::Unavailable(reason);
    let (receiver, read_policy) = handoff_retry_evidence(BackgroundHandoffError::ReceiverUnavailable(reason));
    assert(!read_policy);
    let accepted = require_retryable(receiver, read_policy);
    assert(accepted == Ok(expected));
    let (stale, read_policy) =
        handoff_retry_evidence(BackgroundHandoffError::Ownership(OwnershipError::Stale));
    assert(!read_policy);
    let refused = require_retryable(stale, read_policy);
    assert(refused == Err(OwnershipError::Stale));
}

}
