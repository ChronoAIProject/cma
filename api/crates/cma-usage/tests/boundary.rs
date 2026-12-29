use cma_usage::{
    admission::{AdmissionCause, AdmissionRefusal},
    budget::{
        BudgetError, Closure, ClosureReason, CloudObservation, CloudSpendPolicy,
        OperatorAdmissionState, PlatformAdmissionState, PlatformBudgetPolicy, PlatformPeriodLedger,
    },
    sandbox_metrics::Range,
    sandbox_usage::{UsageError, UsageTotals},
};

mod usage_compatibility;

fn daily_policy() -> PlatformBudgetPolicy {
    PlatformBudgetPolicy {
        period_cap: 100,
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
    }
}

#[test]
fn commitment_uses_every_source_and_signed_storage_limit() {
    let policy = daily_policy();
    let now = 1_700_000_000;
    let mut ledger = PlatformPeriodLedger::open(&policy, 1).unwrap();
    ledger
        .record_cloud(CloudObservation {
            observed_through: now,
            units: 3,
            recorded_at: now,
            settings_revision: 1,
        })
        .unwrap();
    ledger.spent = 1;
    ledger.reserved = 2;
    ledger.adjustments = 4;
    assert_eq!(ledger.committed(&policy, now), Ok(10));
    ledger.spent = 9_223_372_036_854_775_798;
    assert_eq!(
        ledger.committed(&policy, now),
        Ok(9_223_372_036_854_775_807)
    );
    ledger.adjustments = 5;
    assert_eq!(
        ledger.committed(&policy, now),
        Err(BudgetError::Unavailable)
    );
}

#[test]
fn period_revision_preserves_open_liabilities() {
    let policy = daily_policy();
    let extended = PlatformBudgetPolicy {
        period_end: "2023-11-16T22:13:20Z".into(),
        ..policy.clone()
    };
    let now = 1_700_000_000;
    let mut empty = PlatformPeriodLedger::open(&policy, 1).unwrap();
    let mut funded = empty.clone();
    funded.reserved = 1;
    funded.evaluate(&extended, 2, now).unwrap();
    empty.evaluate(&extended, 2, now).unwrap();
    assert_eq!(funded.period_end, 1_700_086_400);
    assert_eq!(funded.reserved, 1);
    assert_eq!(empty.period_end, 1_700_172_800);
}

#[test]
fn spend_refusal_prioritizes_exhaustion_and_metering() {
    let mut state = PlatformAdmissionState {
        configured: true,
        closures: vec![],
        operator_control: OperatorAdmissionState::Unreadable,
    };
    assert_eq!(state.commitment_refusal(), Some(AdmissionRefusal::Paused));
    assert_eq!(
        state.commitment_refusal_for(AdmissionCause::Continuation),
        None
    );
    state.closures.push(Closure {
        reason: ClosureReason::MeteringUnavailable,
        since: 1_700_000_001,
        settings_revision: 2,
        committed_at_entry: 0,
    });
    assert_eq!(
        state.commitment_refusal_for(AdmissionCause::Continuation),
        Some(AdmissionRefusal::Budget(BudgetError::Unavailable))
    );
    state.closures.push(Closure {
        reason: ClosureReason::SpendStop,
        since: 1_700_000_002,
        settings_revision: 2,
        committed_at_entry: 83,
    });
    assert_eq!(
        state.commitment_refusal(),
        Some(AdmissionRefusal::Budget(BudgetError::PlatformExhausted))
    );
}

#[test]
fn measured_quantities_round_binary_half_ties_to_even() {
    use cma_sandbox_contract::sandbox_metrics::{PhysicalSeries, Sample, SourceMetric};
    use cma_usage::sandbox_metrics::{Binding, BindingKind, ProofStatus};
    use cma_usage::sandbox_usage_evidence::{freeze_measured, ExpectedMinute};

    let expected = ExpectedMinute {
        sandbox_id: "sandbox-fixture".into(),
        owner: "owner-fixture".into(),
        bucket_start: 0,
        compute: vec![Range { from: 0, to: 60 }],
        home: vec![],
    };
    let binding = Binding {
        id: "binding-fixture".into(),
        schema_version: 1,
        revision: 1,
        deployment: "fixture".into(),
        cluster: "fixture".into(),
        namespace: "fixture".into(),
        native_sandbox_uid: "native-fixture".into(),
        claim_uid: "claim-fixture".into(),
        sandbox_id: "sandbox-fixture".into(),
        owner_subject: "owner-fixture".into(),
        pod_name: Some("pod-fixture".into()),
        pod_uid: Some("pod-uid-fixture".into()),
        runtime_container_id: Some("container-fixture".into()),
        restart_count: Some(0),
        runtime_generation: Some(1),
        volume_name: "home-fixture".into(),
        volume_uid: "home-uid-fixture".into(),
        kind: BindingKind::Compute,
        cpu_limit_cores: Some(2.0),
        memory_limit_bytes: Some(1024.0),
        valid_from: 0,
        valid_until: Some(60),
        observed_at: 60,
        proof_version: 1,
        proof_status: ProofStatus::Verified,
    };
    for (end, expected_quantity) in [(0.0009765625, "976562"), (0.0029296875, "2929688")] {
        let series = PhysicalSeries {
            metric: SourceMetric::CpuCounter,
            name: "pod-fixture".into(),
            labels: [
                ("cluster".into(), "fixture".into()),
                ("namespace".into(), "fixture".into()),
            ]
            .into(),
            samples: vec![
                Sample {
                    at: 0.0,
                    value: Some(0.0),
                },
                Sample {
                    at: 32.0,
                    value: Some(end),
                },
            ],
        };
        let measured =
            freeze_measured(expected.clone(), vec![binding.clone()], vec![series], true).unwrap();
        assert_eq!(
            measured.fact().metrics[0].quantity.as_deref(),
            Some(expected_quantity)
        );
    }
}

#[cfg(feature = "reporting")]
mod projection_budget;

#[test]
fn lifecycle_observations_keep_disk_and_stop_compute() {
    use cma_types::{SandboxId, SubjectId};
    use cma_usage::{
        sandbox_metrics::Status,
        sandbox_usage::{observe, Allocation, HomeObservation, Observation, UsageEventKind},
    };

    let id = SandboxId("sbx_fixture".into());
    let owner = SubjectId::new("owner-fixture");
    let active = Observation {
        id: &id,
        owner: &owner,
        name: "Fixture",
        status: Status::Active,
        created_at: "2023-11-14T22:13:20Z",
        revision: 1,
        has_runtime: true,
        cpu_millis: 250,
        memory_mib: 512,
        home: Some(HomeObservation {
            has_receipt: true,
            released: false,
            capacity_gib: 8,
        }),
    };
    let (previous, first) = observe(None, &active, 1, active.created_at, false)
        .unwrap()
        .unwrap();
    assert_eq!(first.kind, UsageEventKind::Created);
    assert_eq!(previous.totals, UsageTotals::default());

    let failed = Observation {
        status: Status::Failed,
        revision: 2,
        ..active
    };
    let (current, stopped) = observe(Some(&previous), &failed, 2, "2023-11-14T22:13:30Z", false)
        .unwrap()
        .unwrap();
    assert_eq!(stopped.kind, UsageEventKind::Terminated);
    assert_eq!(
        stopped.quantity,
        UsageTotals {
            uptime_seconds: 10,
            cpu_millis_seconds: 2_500,
            memory_mib_seconds: 5_120,
            disk_gib_seconds: 80,
        }
    );
    assert_eq!(
        current.current_allocation(),
        Allocation {
            disk_gib: 8,
            ..Allocation::default()
        }
    );
    assert_eq!(
        current.totals_at(1_700_000_020).unwrap().disk_gib_seconds,
        160
    );
    assert_eq!(
        observe(Some(&current), &failed, 1, "2023-11-14T22:13:40Z", false),
        Err(UsageError::Conflict)
    );
}

#[test]
fn aggregate_rejects_chunks_longer_than_one_day() {
    use cma_usage::sandbox_metrics::aggregate::aggregate;

    assert!(aggregate(
        &[],
        &[],
        Range {
            from: 1,
            to: 86_401
        }
    )
    .unwrap()
    .is_empty());
    assert_eq!(
        aggregate(
            &[],
            &[],
            Range {
                from: 1,
                to: 86_402
            }
        )
        .unwrap_err()
        .to_string(),
        "aggregate chunk exceeds one day"
    );
}

#[test]
fn completeness_preserves_minute_scope_and_refusal_priority() {
    use cma_usage::completeness_contract::{Number, Statement};

    let original = serde_json::from_str(include_str!(
        "fixtures/cma_minute_completeness_v1/positive-empty-set.canonical.json"
    ))
    .unwrap();
    let mut statement = Statement::from_value(original).unwrap();
    assert_eq!(statement.validate(), Ok(()));
    assert_eq!(statement.scope.start_ms, Number(1_795_132_800_000));
    statement.scope.end_ms.0 += 1;
    assert_eq!(statement.validate(), Err("invalid_minute_scope"));
    statement.minute_start_ms = Number(18_446_744_073_709_551_600);
    assert_eq!(statement.validate(), Err("invalid_minute"));
    statement.schema_version = 2;
    assert_eq!(statement.validate(), Err("invalid_statement_identity"));
}
