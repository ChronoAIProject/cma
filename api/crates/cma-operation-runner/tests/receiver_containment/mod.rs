use cma_operation_runner::agent_ownership::cleanup_pacing::{
    handoff_retry_evidence, BackgroundHandoffError,
};
use cma_operation_runner::agent_ownership::OwnershipError;
use cma_operation_runner::receiver::require_retryable;

#[test]
fn only_unavailable_release_samples_the_policy() {
    let release_error = OwnershipError::Unavailable("release".into());
    let (release, samples_policy) =
        handoff_retry_evidence(BackgroundHandoffError::Ownership(release_error.clone()));
    assert!(samples_policy);
    assert_eq!(require_retryable(release, samples_policy), Ok(release_error));

    let (receiver, samples_policy) = handoff_retry_evidence(
        BackgroundHandoffError::ReceiverUnavailable("receiver".into()),
    );
    assert!(!samples_policy);
    assert_eq!(
        require_retryable(receiver, samples_policy),
        Ok(OwnershipError::Unavailable("receiver".into()))
    );

    let (stale, samples_policy) =
        handoff_retry_evidence(BackgroundHandoffError::Ownership(OwnershipError::Stale));
    assert!(!samples_policy);
    assert_eq!(require_retryable(stale, samples_policy), Err(OwnershipError::Stale));
}
