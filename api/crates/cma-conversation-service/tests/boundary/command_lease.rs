use cma_conversation_service::agent_command_worker::renew_plan::{
    completed_renewal, scheduled_renewal, RenewalDeadline, RenewalUpdate,
};

#[test]
fn renewal_uses_the_earlier_deadline() {
    assert!(matches!(
        scheduled_renewal(9_999_999_999, 10_000_000_000),
        RenewalDeadline::ConfirmedSafetyDeadline
    ));
    assert!(matches!(
        scheduled_renewal(10_000_000_000, 10_000_000_000),
        RenewalDeadline::Scheduled
    ));
    assert!(matches!(
        scheduled_renewal(10_000_000_001, 10_000_000_000),
        RenewalDeadline::Scheduled
    ));
}

#[test]
fn renewal_never_restores_an_expired_window() {
    assert!(matches!(
        completed_renewal(0, 30_000_000_000),
        RenewalUpdate::Expired
    ));
    assert!(matches!(completed_renewal(1, 0), RenewalUpdate::Keep));
    assert!(matches!(completed_renewal(1, 1), RenewalUpdate::Keep));
    assert!(matches!(completed_renewal(1, 2), RenewalUpdate::Extend));
}
