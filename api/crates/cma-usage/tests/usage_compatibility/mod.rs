use cma_usage::{
    budget::{
        BudgetError, ClosureReason, CloudObservation, CloudSpendPolicy, PlatformBudgetPolicy,
        PlatformPeriodLedger, SpendLevels,
    },
    sandbox_metrics::{Range, ReportInput},
    sandbox_usage::{UsageError, UsageEvent, UsageTotals},
    sandbox_usage_evidence::project,
};
use serde_json::json;

fn event() -> UsageEvent {
    serde_json::from_value(json!({
        "sandbox_id": "sbx_metered",
        "owner": "owner-metered",
        "revision": 9,
        "source_seq": 12,
        "kind": "paused",
        "started_at": 59,
        "ended_at": 121,
        "allocation": {"running": true, "cpu_millis": 250, "memory_mib": 512, "disk_gib": 8},
        "next_allocation": {"running": false, "cpu_millis": 0, "memory_mib": 0, "disk_gib": 8},
        "status": "paused",
        "quantity": {
            "uptime_seconds": 62, "cpu_millis_seconds": 15_500,
            "memory_mib_seconds": 31_744, "disk_gib_seconds": 496
        }
    }))
    .unwrap()
}

#[test]
fn billed_interval_preserves_quantity_and_stored_shape() {
    let event = event();
    assert_eq!(event.transaction_id(), "cma-usage:sbx_metered:9");
    assert_eq!(
        event.within(60, 120),
        Ok(UsageTotals {
            uptime_seconds: 60,
            cpu_millis_seconds: 15_000,
            memory_mib_seconds: 30_720,
            disk_gib_seconds: 480,
        })
    );
    assert_eq!(event.within(121, 200), Ok(UsageTotals::default()));
    assert_eq!(event.within(120, 60), Err(UsageError::InvalidTime));
    assert_eq!(
        serde_json::to_value(&event).unwrap()["quantity"],
        json!({"uptime_seconds": 62, "cpu_millis_seconds": 15500,
               "memory_mib_seconds": 31744, "disk_gib_seconds": 496})
    );
    assert_eq!(
        event.allocation.usage(u64::MAX / 512 + 1),
        Err(UsageError::Overflow)
    );
    assert_eq!(
        UsageTotals {
            uptime_seconds: 1,
            cpu_millis_seconds: 2,
            memory_mib_seconds: 4,
            disk_gib_seconds: 8,
        }
        .checked_add(&UsageTotals {
            uptime_seconds: 10,
            cpu_millis_seconds: 20,
            memory_mib_seconds: 40,
            disk_gib_seconds: 80,
        }),
        Ok(UsageTotals {
            uptime_seconds: 11,
            cpu_millis_seconds: 22,
            memory_mib_seconds: 44,
            disk_gib_seconds: 88,
        }),
    );
    assert_eq!(
        UsageTotals {
            disk_gib_seconds: u64::MAX,
            ..UsageTotals::default()
        }
        .checked_add(&event.quantity),
        Err(UsageError::Overflow)
    );
}

#[test]
fn minute_evidence_preserves_partial_buckets_and_cursor_limit() {
    let mut event = event();
    let first = project(&event, 59).unwrap();
    let quantities: Vec<_> = first
        .facts
        .iter()
        .map(|fact| {
            (
                fact.part,
                fact.bucket_start,
                fact.quantity.cpu_millis_seconds,
            )
        })
        .collect();
    assert_eq!(quantities, [(0, 0, 250), (1, 60, 15_000), (2, 120, 250)]);
    assert_eq!((first.next_second, first.complete), (121, true));
    assert_eq!(project(&event, 61), Err(UsageError::InvalidTime));
    event.ended_at = 3_841;
    event.quantity = UsageTotals {
        uptime_seconds: 3_782,
        cpu_millis_seconds: 945_500,
        memory_mib_seconds: 1_936_384,
        disk_gib_seconds: 30_256,
    };
    let page = project(&event, 59).unwrap();
    assert_eq!(
        (page.facts.len(), page.next_second, page.complete),
        (64, 3_840, false)
    );
    let last = project(&event, 3_840).unwrap();
    assert_eq!(
        (last.facts.len(), last.next_second, last.complete),
        (1, 3_841, true)
    );
    assert_eq!(last.facts[0].retained_home_seconds, 1);
}

#[test]
fn reports_bound_half_open_ranges_and_unaligned_chart_points() {
    assert_eq!(Range { from: 10, to: 3 }.seconds(), 0);
    assert_eq!(
        Range { from: 10, to: 20 }.intersect(Range { from: 20, to: 30 }),
        Range { from: 20, to: 20 },
    );
    assert_eq!(Range { from: 1, to: 4 }.seconds(), 3);
    assert_eq!(
        Range { from: 10, to: 20 }.intersect(Range { from: 13, to: 22 }),
        Range { from: 13, to: 20 },
    );
    let input = ReportInput {
        from: Some(1),
        to: Some(604_801),
        ..ReportInput::default()
    };
    assert_eq!(input.validate(604_801).unwrap().step_seconds, 600);
    assert_eq!(
        ReportInput {
            from: Some(1),
            to: Some(2_592_001),
            ..ReportInput::default()
        }
        .validate(2_592_001)
        .unwrap()
        .step_seconds,
        3_600
    );
    let error = ReportInput {
        from: Some(1),
        to: Some(2_592_002),
        step_seconds: Some(1),
        ..ReportInput::default()
    }
    .validate(2_592_002)
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Use a past half-open UTC range of at most 30 days."
    );
}

#[test]
fn period_limits_rounding_and_spend_stop_preserve_exact_values() {
    let start = 1_700_000_000;
    let end = 1_700_086_400;
    let mut policy = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "2023-11-14T22:13:20Z".into(),
        period_end: "2023-11-15T22:13:20Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: Some(CloudSpendPolicy {
            run_rate_units_per_day: 1,
            max_observation_age_seconds: 60,
        }),
    };
    assert_eq!(policy.period_bounds(), Ok((start, end)));
    assert_eq!(
        policy.levels(),
        Ok(SpendLevels {
            warning: 80,
            stop: 90,
            disposable: 83
        })
    );
    let mut ledger = PlatformPeriodLedger::open(&policy, 2).unwrap();
    ledger
        .record_cloud(CloudObservation {
            observed_through: start,
            units: 81,
            recorded_at: start,
            settings_revision: 2,
        })
        .unwrap();
    assert_eq!(ledger.cloud_committed(&policy, start + 60), Ok(82));
    assert_eq!(
        ledger.cloud_committed(&policy, start + 61),
        Err(BudgetError::Unavailable)
    );
    let before = ledger.clone();
    let refusal = ledger
        .reserve_commitment(&policy, 2, 2, start + 1)
        .unwrap_err();
    assert_eq!(refusal.reason, BudgetError::PlatformExhausted);
    assert_eq!(
        refusal
            .closures
            .iter()
            .map(|closure| closure.reason)
            .collect::<Vec<_>>(),
        [ClosureReason::SpendWarning]
    );
    assert_eq!(ledger, before);
    assert_eq!(
        ledger.reserve_commitment(&policy, 2, 1, start + 1).unwrap()[0].reason,
        ClosureReason::SpendWarning
    );
    let refusal = ledger
        .reserve_commitment(&policy, 2, 0, start + 1)
        .unwrap_err();
    assert_eq!(refusal.closures[0].reason, ClosureReason::SpendStop);
    policy.period_end = policy.period_start.clone();
    assert_eq!(policy.period_bounds(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn minute_evidence_refuses_cursor_before_source_quantity_and_preserves_wire_fields() {
    let mut event = event();
    let last = project(&event, 120).unwrap();
    assert_eq!(
        serde_json::to_value(&last.facts[0]).unwrap(),
        json!({
            "part": 2, "bucket_start": 120, "started_at": 120, "ended_at": 121,
            "quantity": {"uptime_seconds": 1, "cpu_millis_seconds": 250,
                "memory_mib_seconds": 512, "disk_gib_seconds": 8},
            "retained_home_seconds": 1
        })
    );

    event.quantity.cpu_millis_seconds += 1;
    assert_eq!(project(&event, 61), Err(UsageError::InvalidTime));
    assert_eq!(project(&event, 120), Err(UsageError::Conflict));
    event.ended_at = 9_223_372_036_854_775;
    event.allocation.cpu_millis = u32::MAX;
    assert_eq!(project(&event, 59), Err(UsageError::Overflow));

    event.ended_at = 59;
    event.quantity = UsageTotals::default();
    let empty = project(&event, 59).unwrap();
    assert!(empty.facts.is_empty());
    assert_eq!((empty.next_second, empty.complete), (59, true));
}

#[test]
fn usage_event_wire_preserves_order_and_refuses_unknown_fields() {
    let expected = concat!(
        r#"{"sandbox_id":"sbx_metered","owner":"owner-metered","revision":9,"source_seq":12,"kind":"paused","started_at":59,"ended_at":121,"#,
        r#""allocation":{"running":true,"cpu_millis":250,"memory_mib":512,"disk_gib":8},"#,
        r#""next_allocation":{"running":false,"cpu_millis":0,"memory_mib":0,"disk_gib":8},"status":"paused","#,
        r#""quantity":{"uptime_seconds":62,"cpu_millis_seconds":15500,"memory_mib_seconds":31744,"disk_gib_seconds":496}}"#,
    );
    let original = event();
    assert_eq!(serde_json::to_string(&original).unwrap(), expected);
    assert_eq!(
        serde_json::from_str::<UsageEvent>(expected).unwrap(),
        original
    );
    let with_extra = expected.replacen(r#""source_seq":12"#, r#""source_seq":12,"extra":1"#, 1);
    let error = serde_json::from_str::<UsageEvent>(&with_extra).unwrap_err();
    assert!(error.to_string().starts_with("unknown field `extra`"));
    let duplicate = expected.replacen(r#""revision":9"#, r#""revision":9,"revision":10"#, 1);
    let error = serde_json::from_str::<UsageEvent>(&duplicate).unwrap_err();
    assert!(error.to_string().starts_with("duplicate field `revision`"));
}
