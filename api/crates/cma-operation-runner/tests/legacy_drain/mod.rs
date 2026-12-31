use cma_operation_runner::legacy_drain::{
    legacy_drain_confirmation, legacy_handoff_outcome, lifecycle_drain_budget_ns,
    LegacyHandoffOutcome,
};

#[test]
fn uses_the_exact_lifecycle_budget() {
    assert_eq!(lifecycle_drain_budget_ns(0), 0);
    assert_eq!(lifecycle_drain_budget_ns(4_999_999_999), 4_999_999_999);
    assert_eq!(lifecycle_drain_budget_ns(5_000_000_000), 5_000_000_000);
    assert_eq!(lifecycle_drain_budget_ns(u128::MAX), 5_000_000_000);
}

#[test]
fn receiver_failure_precedes_lease_failure() {
    let receivers = [Ok(()), Err("receiver")];
    assert_eq!(
        legacy_drain_confirmation(&receivers, &Err("lease")),
        Err("Agent Manager receiver drain was not confirmed")
    );
    assert_eq!(
        legacy_drain_confirmation(&receivers[..1], &Err("lease")),
        Err("Agent Manager lease operation drain was not confirmed")
    );
    assert_eq!(
        legacy_drain_confirmation::<(), &str, &str>(&[], &Ok(())),
        Ok(())
    );
}

#[test]
fn handoff_result_keeps_exact_failure_and_release_evidence() {
    assert!(matches!(
        legacy_handoff_outcome(Ok::<(), u8>(()), false),
        LegacyHandoffOutcome::AlreadyComplete
    ));
    assert!(matches!(
        legacy_handoff_outcome(Ok::<(), u8>(()), true),
        LegacyHandoffOutcome::Released
    ));
    assert!(matches!(
        legacy_handoff_outcome(Err(17), true),
        LegacyHandoffOutcome::Failed {
            phase: "durable_release",
            error: 17
        }
    ));
    assert!(matches!(
        legacy_handoff_outcome(Err(13), false),
        LegacyHandoffOutcome::Failed {
            phase: "receiver_revocation",
            error: 13
        }
    ));
}
