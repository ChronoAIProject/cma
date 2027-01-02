use cma_pools::target_step::{target_retry_at_ms, target_revisit_wait_ms, PoolStep};

#[test]
fn target_outcomes_keep_labels_and_exact_retry_times() {
    use PoolStep::*;

    let outcomes = [
        (Steady, "steady", None),
        (Converged, "converged", None),
        (Busy, "busy", None),
        (Superseded, "superseded", None),
        (Failed("same cause".into()), "failed", None),
        (Activated, "activated", None),
        (Draining, "draining", None),
        (Removing, "removing", None),
        (Retired, "retired", None),
        (WaitingUntil(-10), "waiting_cooldown", Some(-10)),
        (IdleUntil(70), "idle_ttl", Some(70)),
        (WaitingForClaims, "waiting_claims", None),
        (WaitingForProvider, "waiting_provider", None),
        (WaitingForMutation, "waiting_mutation", None),
        (Lost, "lost", None),
    ];
    for (step, label, retry) in outcomes {
        assert_eq!(step.label(), label);
        assert_eq!(step.retry_at_ms(), retry);
        assert_eq!(target_retry_at_ms(&Ok::<_, ()>(step), None), retry);
    }
    assert_eq!(target_retry_at_ms(&Ok::<_, ()>(Busy), Some(83)), Some(83));
    assert_eq!(
        target_retry_at_ms(&Ok::<_, ()>(WaitingUntil(12)), Some(83)),
        Some(12)
    );
    assert_eq!(target_retry_at_ms(&Err("failed"), Some(83)), None);
}

#[test]
fn target_revisit_wait_keeps_the_original_millisecond_bounds() {
    assert_eq!(target_revisit_wait_ms(8, 19), 11);
    assert_eq!(target_revisit_wait_ms(19, 19), 0);
    assert_eq!(target_revisit_wait_ms(19, 8), 0);
    assert_eq!(target_revisit_wait_ms(i64::MAX, i64::MIN), 0);
    assert_eq!(target_revisit_wait_ms(i64::MIN, i64::MAX), 9_223_372_036_854_775_807);
}
