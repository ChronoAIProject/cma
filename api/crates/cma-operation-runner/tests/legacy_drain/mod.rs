use cma_operation_runner::legacy_drain::{legacy_drain_confirmation, lifecycle_drain_budget_ns};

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
