use cma_operation_runner::agent_ownership::cleanup_pacing::{
    background_handoff_error, cleanup_attempt_slot, BackgroundHandoffError,
};
use cma_sandbox_domain::ownership::OwnershipError;

#[test]
fn admits_cleanup_only_with_a_spare_slot_for_this_agent() {
    assert!(cleanup_attempt_slot(false, 0, 1));
    assert!(!cleanup_attempt_slot(true, 0, 1));
    assert!(!cleanup_attempt_slot(false, 0, 0));
    assert!(!cleanup_attempt_slot(false, 1, 1));
    assert!(!cleanup_attempt_slot(false, usize::MAX, usize::MAX));
}

#[test]
fn handoff_unavailability_uses_the_receiver_acknowledgement() {
    let error = OwnershipError::Unavailable("lost".into());
    let before = background_handoff_error(false, error.clone());
    assert!(matches!(
        &before,
        BackgroundHandoffError::ReceiverUnavailable(reason) if reason == "lost"
    ));
    assert_eq!(before.into_ownership_error(), error);
    let after = background_handoff_error(true, error.clone());
    assert!(matches!(&after, BackgroundHandoffError::Ownership(value) if value == &error));
    assert_eq!(after.into_ownership_error(), error);

    for error in [
        OwnershipError::IncompatibleProtocol,
        OwnershipError::Invalid("invalid".into()),
        OwnershipError::Stale,
    ] {
        for acknowledged in [false, true] {
            let result = background_handoff_error(acknowledged, error.clone());
            assert!(matches!(&result, BackgroundHandoffError::Ownership(value) if value == &error));
            assert_eq!(result.into_ownership_error(), error);
        }
    }
}
