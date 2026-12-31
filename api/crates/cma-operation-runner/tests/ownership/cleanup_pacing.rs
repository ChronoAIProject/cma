use cma_operation_runner::agent_ownership::cleanup_pacing::{
    background_handoff_error, cleanup_attempt_slot, cleanup_deferral, cleanup_history_agent,
    cleanup_intervention_required,
    confirmed_cleanup_binding, BackgroundHandoffError, CleanupDeferral,
};
use cma_sandbox_domain::ownership::OwnershipError;

#[test]
fn admits_cleanup_only_with_a_spare_slot_for_this_agent() {
    assert!(cleanup_attempt_slot(false, 0, 1));
    assert!(!cleanup_attempt_slot(true, 0, 1));
    assert!(!cleanup_attempt_slot(false, 0, 0));
    assert!(!cleanup_attempt_slot(false, 1, 1));
    assert!(!cleanup_attempt_slot(false, usize::MAX, usize::MAX));

    use CleanupDeferral::*;
    for (enabled, active, cooldown, expected) in [
        (false, Some(true), Some(1), Disabled),
        (true, None, Some(1), ReadActive),
        (true, Some(true), None, Deferred),
        (true, Some(false), None, ReadCooldown),
        (true, Some(false), Some(0), Due),
        (true, Some(false), Some(1), Deferred),
        (true, Some(false), Some(u128::MAX), Deferred),
    ] {
        assert_eq!(cleanup_deferral(enabled, active, cooldown), expected);
    }
}

#[test]
fn cleanup_intervention_starts_at_the_tenth_failure() {
    assert!(!cleanup_intervention_required(9));
    assert!(cleanup_intervention_required(10));
    assert!(cleanup_intervention_required(u32::MAX));
}

#[test]
fn cleanup_history_checks_only_a_confirmed_original_binding() {
    assert_eq!(confirmed_cleanup_binding(Some((12u8, true))), Some(12));
    assert_eq!(confirmed_cleanup_binding(Some((12u8, false))), None);
    assert_eq!(confirmed_cleanup_binding::<u8>(None), None);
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

#[test]
fn cleanup_acknowledgement_preserves_the_agent_when_enabled() {
    let agent = String::from("agent-original");
    let acknowledged = cleanup_history_agent(true, &agent).unwrap();
    assert!(std::ptr::eq(acknowledged, &agent));
    assert!(cleanup_history_agent(false, &agent).is_none());
}
