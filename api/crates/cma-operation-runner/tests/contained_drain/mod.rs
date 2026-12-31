use cma_operation_runner::agent_ownership::Settlement;
use cma_operation_runner::contained_drain::{
    contained_drain_confirmation, contained_membership_route, contained_receiver_label,
    supervisor_exit, supervisor_expiry_sample, DrainMembership,
};
use cma_operation_runner::receiver::DrainCause;

#[test]
fn membership_route_preserves_live_cause_and_checks_expiry_first() {
    for cause in [
        DrainCause::PreStop,
        DrainCause::Shutdown,
        DrainCause::OwnershipFailure,
        DrainCause::HttpFailure,
        DrainCause::StartupStalled,
    ] {
        assert_eq!(
            contained_membership_route(DrainMembership::Live(cause)),
            (cause, true)
        );
    }
    assert_eq!(
        contained_membership_route(DrainMembership::Expired),
        (DrainCause::OwnershipFailure, false)
    );
}

#[test]
fn supervisor_expiry_sample_requires_recovery_and_failed_exit() {
    assert!(supervisor_expiry_sample(Ok(Err(())), true));
    assert!(!supervisor_expiry_sample(Ok(Err(())), false));
    assert!(!supervisor_expiry_sample(Ok(Ok(())), true));
    assert!(!supervisor_expiry_sample(Err(true), true));
    assert!(!supervisor_expiry_sample(Err(false), true));
}

#[test]
fn supervisor_exit_distinguishes_cancellation_expiry_and_failure() {
    for receipt in [Ok(Ok(())), Err(true)] {
        assert_eq!(supervisor_exit(receipt, false), Ok(()));
        assert_eq!(supervisor_exit(receipt, true), Ok(()));
    }
    assert_eq!(supervisor_exit(Ok(Err(())), true), Ok(()));
    assert_eq!(
        supervisor_exit(Ok(Err(())), false),
        Err("Agent Manager supervisor reported an ownership failure")
    );
    assert_eq!(
        supervisor_exit(Err(false), true),
        Err("Agent Manager supervisor terminated unexpectedly")
    );
}

#[test]
fn contained_drain_keeps_supervisor_then_lease_then_receiver_precedence() {
    let failed = Err("original supervisor error".to_owned());
    let handoffs = [Err::<(), u8>(9)];
    let custody = Err(7u8);
    assert_eq!(
        contained_drain_confirmation(&failed, &custody, &handoffs),
        Err("original supervisor error")
    );
    assert_eq!(
        contained_drain_confirmation(&Ok(()), &custody, &handoffs),
        Err("Agent Manager lease operation drain was not confirmed")
    );
    assert_eq!(
        contained_drain_confirmation(&Ok(()), &Ok::<(), u8>(()), &handoffs),
        Err("Agent Manager receiver drain was not confirmed")
    );
    assert_eq!(
        contained_drain_confirmation(&Ok(()), &Ok::<(), u8>(()), &[Ok::<(), u8>(())]),
        Ok(())
    );
}

#[test]
fn contained_receiver_label_distinguishes_all_outcomes() {
    assert_eq!(contained_receiver_label(&Ok::<_, u8>(Settlement::Released)), "released");
    assert_eq!(
        contained_receiver_label(&Ok::<_, u8>(Settlement::Superseded { newer_epoch: 4 })),
        "superseded"
    );
    assert_eq!(contained_receiver_label(&Err::<Settlement, _>(9u8)), "incomplete");
}
