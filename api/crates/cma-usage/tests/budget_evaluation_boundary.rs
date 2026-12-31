use cma_usage::budget::{Closure, ClosureReason, Evaluation};
use cma_usage::budget_evaluation_rules::{
    budget_evaluation_after_fence, budget_evaluation_requires_write,
};

#[test]
fn evaluation_writes_for_a_change_or_at_the_exact_refresh() {
    let unchanged = Evaluation::default();
    assert!(!budget_evaluation_requires_write(&unchanged, 100, 99));
    assert!(!budget_evaluation_requires_write(&unchanged, 100, 159));
    assert!(budget_evaluation_requires_write(&unchanged, 100, 160));

    let lift = Evaluation {
        entered: vec![],
        lifted: vec![ClosureReason::SpendStop],
    };
    assert!(budget_evaluation_requires_write(&lift, 100, 99));
    let entry = Evaluation {
        entered: vec![Closure {
            reason: ClosureReason::SpendStop,
            since: 100,
            settings_revision: 3,
            committed_at_entry: 19,
        }],
        lifted: vec![],
    };
    assert!(budget_evaluation_requires_write(&entry, 100, 100));
}

#[test]
fn a_stale_evaluation_returns_no_entries_or_lifts() {
    let retained = Evaluation {
        entered: vec![Closure {
            reason: ClosureReason::SpendStop,
            since: 120,
            settings_revision: 3,
            committed_at_entry: 19,
        }],
        lifted: vec![ClosureReason::MeteringUnavailable],
    };
    assert_eq!(
        budget_evaluation_after_fence(retained.clone(), true),
        retained
    );
    assert_eq!(
        budget_evaluation_after_fence(retained, false),
        Evaluation::default()
    );
}

#[cfg(feature = "reporting")]
mod runner {
    use std::cell::RefCell;

    use cma_usage::budget::{
        BudgetError, Closure, ClosureReason, CloudObservation, CloudSpendPolicy, Evaluation,
        PlatformBudgetPolicy, PlatformPeriodLedger,
    };
    use cma_usage::budget_evaluation::persist_budget_evaluation;

    #[tokio::test]
    async fn the_actual_snapshot_reaches_the_fence_before_any_alert() {
        let now = 1_798_848_000;
        let policy = PlatformBudgetPolicy {
            period_cap: 10_000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2100-01-01T00:00:00Z".into(),
            warning_percent: 80,
            stop_percent: 100,
            protected_reserve: 0,
            lag_allowance: 0,
            cloud: Some(CloudSpendPolicy {
                run_rate_units_per_day: 1,
                max_observation_age_seconds: 3600,
            }),
        };
        let mut ledger = PlatformPeriodLedger::open(&policy, 2).unwrap();
        ledger.revision = 11;
        ledger.evaluated_at = now - 10;
        ledger
            .record_cloud(CloudObservation {
                observed_through: now,
                units: policy.period_cap,
                recorded_at: now,
                settings_revision: 2,
            })
            .unwrap();
        let mut expected_ledger = ledger.clone();
        let expected = expected_ledger.evaluate(&policy, 2, now).unwrap();
        assert!(expected
            .entered
            .iter()
            .any(|closure| closure.reason == ClosureReason::SpendStop));

        for fence in [Ok(true), Ok(false), Err(BudgetError::Unavailable)] {
            let effects = RefCell::new(Vec::new());
            let result = persist_budget_evaluation(
                &policy,
                2,
                ledger.clone(),
                now,
                async |revision, expected, next: PlatformPeriodLedger| {
                    assert_eq!((revision, expected), (2, 11));
                    assert_eq!(next, expected_ledger);
                    assert!(effects.borrow().is_empty());
                    effects.borrow_mut().push(None);
                    fence
                },
                |entry: &Closure| effects.borrow_mut().push(Some(entry.clone())),
            )
            .await;
            let mut expected_effects = vec![None];
            match fence {
                Ok(true) => {
                    assert_eq!(result, Ok(Some(expected.clone())));
                    expected_effects.extend(expected.entered.iter().cloned().map(Some));
                }
                Ok(false) => assert_eq!(result, Ok(Some(Evaluation::default()))),
                Err(reason) => assert_eq!(result, Err(reason)),
            }
            assert_eq!(effects.into_inner(), expected_effects);
        }
    }
}
