use cma_usage::{
    admission::{AdmissionCause, AdmissionRefusal},
    budget::{
        BudgetError, Closure, ClosureReason, CloudObservation, CloudSpendPolicy,
        OperatorAdmissionState, PlatformAdmissionState, PlatformBudgetPolicy, PlatformPeriodLedger,
    },
    sandbox_metrics::Range,
    sandbox_usage::{UsageError, UsageTotals},
};

mod checkpoint_sweep;
mod completeness_contract;
mod report_query_validation;
mod stored_certification;
mod usage_compatibility;

#[test]
fn delivery_chooses_waiting_heads_and_first_inventory_audits() {
    use cma_usage::delivery_sweep::*;
    use DeliveryPage::{Inventory, Waiting};
    assert_eq!(delivery_pages(false), (Waiting, Inventory));
    assert_eq!(delivery_pages(true), (Inventory, Waiting));
    let allocated = DeliveryMember::Allocated { id: "stream".into(), namespace: "active".into() };
    let foreign = DeliveryMember::Allocated { id: "stream".into(), namespace: "foreign".into() };
    let measured = |source: &str, id: &str, schema| DeliveryMember::Measured {
        schema, canonical_stream: true, canonical_source: true,
        key: "delivery/active/stream".into(), expected_key: "delivery/active/stream".into(),
        stream: "stream".into(), metadata_id: id.into(), source: "source".into(),
        metadata_source: source.into(), namespace: "active".into(),
    };
    let visit = |ms, overlap, member: Option<&DeliveryMember>| {
        delivery_visit(ms, overlap, "stream", "active", member)
    };
    assert_eq!(visit(0, false, None), VisitAdmission::ReadMember);
    assert_eq!(visit(0, true, None), VisitAdmission::Skip);
    assert_eq!(visit(0, false, Some(&allocated)), VisitAdmission::Visit);
    assert_eq!(visit(4_000, false, Some(&allocated)), VisitAdmission::EndTick);
    assert_eq!(visit(0, false, Some(&foreign)), VisitAdmission::Skip);
    assert_eq!(visit(0, false, Some(&DeliveryMember::Missing)), VisitAdmission::Skip);
    assert_eq!(visit(0, false, Some(&measured("source", "stream", Some(1)))), VisitAdmission::Visit);
    assert_eq!(visit(0, false, Some(&measured("wrong", "stream", Some(1)))), VisitAdmission::Skip);
    assert_eq!(visit(0, false, Some(&measured("source", "wrong", Some(1)))), VisitAdmission::Skip);
    assert_eq!(visit(0, false, Some(&measured("source", "stream", Some(2)))), VisitAdmission::Skip);
    assert!(matches!(delivery_head::<u64>(Waiting, 0, None), DeliveryRead::Skip));
    assert!(matches!(delivery_head::<u64>(Inventory, 32, None), DeliveryRead::Skip));
    assert!(matches!(delivery_head::<u64>(Inventory, 0, None), DeliveryRead::Audit));
    assert!(matches!(delivery_head(Inventory, 0, Some(7u64)), DeliveryRead::Pending(7)));
}

#[test]
fn delivery_sweep_is_bounded_and_advances_only_on_new_receipts() {
    use cma_usage::{
        delivery_sweep::{delivery_step, DeliveryStep::*, EVENTS_PER_VISIT, TICK_BUDGET_MS},
        opening_delivery::EventDisposition,
    };
    let accepted = EventDisposition::Accepted(1u64);
    let held = EventDisposition::Hold("invalid_response");
    let retry = EventDisposition::Retry { delay: Some(30), reason: "outcome_unknown" };
    let forbidden = EventDisposition::ProducerForbidden;
    let step = |ms, count, disposition, audit, recorded| {
        delivery_step(ms, count, EVENTS_PER_VISIT, disposition, audit, recorded)
    };
    assert_eq!(step(TICK_BUDGET_MS - 1, 31, Some(&accepted), false, true), NextEvent);
    assert_eq!(step(TICK_BUDGET_MS, 1, Some(&accepted), false, true), EndTick);
    assert_eq!(step(0, 32, Some(&accepted), false, true), NextStream);
    assert_eq!(step(0, 1, Some(&accepted), true, true), NextStream);
    assert_eq!(step(0, 1, Some(&accepted), false, false), NextStream);
    assert_eq!(step(0, 1, Some(&held), false, true), NextStream);
    assert_eq!(step(0, 1, Some(&retry), false, true), NextStream);
    assert_eq!(step(0, 0, None, false, false), NextStream);
    assert_eq!(step(0, 1, Some(&forbidden), false, false), EndTick);
}

#[test]
fn opening_replay_limits_resends_to_refused_unreceipted_first_events() {
    use cma_usage::opening_replay::{opening_claim, OpeningClaim};

    let opening = |held, reason, generation| {
        opening_claim(
            1,
            Some(-1),
            Some("stream_open"),
            held,
            reason,
            generation,
            false,
        )
    };
    for reason in ["invalid_contract", "produced_at_in_future"] {
        for generation in 1..=3 {
            assert_eq!(
                opening(true, Some(reason), generation),
                OpeningClaim::ReplayAfter(30)
            );
        }
        for generation in [i64::MIN, 0, 4, i64::MAX] {
            assert_eq!(opening(true, Some(reason), generation), OpeningClaim::Hold);
        }
    }
    for reason in [
        None,
        Some("invalid_request"),
        Some("identity_conflict"),
        Some("invalid_response"),
    ] {
        assert_eq!(opening(true, reason, 1), OpeningClaim::Hold);
    }
    for (sequence, part, kind, receipt) in [
        (2, Some(-1), Some("stream_open"), false),
        (1, Some(0), Some("stream_open"), false),
        (1, None, Some("stream_open"), false),
        (1, Some(-1), Some("usage"), false),
        (1, Some(-1), None, false),
        (1, Some(-1), Some("stream_open"), true),
    ] {
        assert_eq!(
            opening_claim(
                sequence,
                part,
                kind,
                true,
                Some("invalid_contract"),
                1,
                receipt
            ),
            OpeningClaim::Hold
        );
    }
    assert_eq!(
        opening(true, Some("opening_replay"), 3),
        OpeningClaim::ReplayAfter(30)
    );
    assert_eq!(
        opening(true, Some("opening_replay"), 4),
        OpeningClaim::ReceiptOnly
    );
    assert_eq!(
        opening(true, Some("opening_replay"), 5),
        OpeningClaim::ReceiptOnly
    );
    assert_eq!(
        opening(false, Some("outcome_unknown"), 4),
        OpeningClaim::Ordinary
    );
}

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
fn admission_closure_views_distinguish_warning_from_stop() {
    let warning = Closure {
        reason: ClosureReason::SpendWarning,
        since: 1_700_000_001,
        settings_revision: 7,
        committed_at_entry: 80,
    };
    let mut state = PlatformAdmissionState {
        configured: true,
        operator_control: OperatorAdmissionState::from(None),
        closures: vec![warning.clone()],
    };
    let mut ledger = PlatformPeriodLedger::open(&daily_policy(), 7).unwrap();
    ledger.closures.push(warning);

    assert!(state.closed_for_registration());
    assert!(ledger.closed_for_registration());
    assert!(!state.closed_for_commitments());
    assert!(!ledger.closed_for_commitments());
    assert_eq!(state.commitment_refusal(), None);

    state.operator_control = OperatorAdmissionState::Unreadable;
    assert!(state.closed_for_commitments());
    assert_eq!(state.commitment_refusal(), Some(AdmissionRefusal::Paused));
    assert_eq!(
        state.commitment_refusal_for(AdmissionCause::Continuation),
        None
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
    let released = Observation {
        home: Some(HomeObservation {
            has_receipt: true,
            released: true,
            capacity_gib: 8,
        }),
        ..active
    };
    assert_eq!(
        Allocation::from_sandbox(released),
        Allocation {
            running: true,
            cpu_millis: 250,
            memory_mib: 512,
            disk_gib: 0,
        }
    );
    assert_eq!(
        stopped.within(1_700_000_006, 1_700_000_005),
        Err(UsageError::InvalidTime)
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
fn lifecycle_sequence_preserves_revision_quantity_and_event_projection() {
    use cma_types::{SandboxId, SubjectId};
    use cma_usage::{
        sandbox_metrics::Status,
        sandbox_usage::{
            observe, observe_capture_checkpoint, observe_funded_checkpoint, rebaseline,
            Observation, UsageEventKind,
        },
    };

    let sandbox_id = SandboxId("sbx_fixture".into());
    let owner = SubjectId::new("owner-fixture");
    let active = Observation {
        id: &sandbox_id,
        owner: &owner,
        name: "first",
        status: Status::Active,
        created_at: "2023-11-14T22:13:20Z",
        revision: 4,
        has_runtime: true,
        cpu_millis: 250,
        memory_mib: 512,
        home: None,
    };
    assert_eq!(
        observe(None, &active, 2, "1970-01-01T00:00:00Z", true),
        Err(UsageError::InvalidTime)
    );
    assert_eq!(
        observe(None, &active, 2, "2023-11-14T22:13:19Z", true),
        Err(UsageError::InvalidTime)
    );
    let (initial, _) = observe(None, &active, 1, active.created_at, false)
        .unwrap()
        .unwrap();
    assert_eq!(
        observe(Some(&initial), &active, 1, "2023-11-14T22:13:21Z", false),
        Ok(None)
    );
    let renamed = Observation {
        name: "updated",
        ..active
    };
    assert_eq!(
        observe(Some(&initial), &renamed, 1, active.created_at, true),
        Err(UsageError::Conflict)
    );

    let updated = Observation {
        name: "updated",
        revision: 9,
        ..active
    };
    let (state, event) = observe(Some(&initial), &updated, 2, "2023-11-14T22:13:19Z", false)
        .unwrap()
        .unwrap();
    assert_eq!(event.kind, UsageEventKind::StateChanged);
    assert_eq!(event.started_at, 1_700_000_000);
    assert_eq!(event.ended_at, 1_700_000_000);
    assert_eq!(event.source_seq, 2);
    assert_eq!(event.revision, 2);
    assert_eq!(event.owner, owner);
    assert_eq!(event.quantity, UsageTotals::default());
    assert_eq!(state.name, "updated");
    assert_eq!(state.tracking_started_at, 1_700_000_000);
    assert_eq!(state.source_revision, 9);
    assert_eq!(state.source_seq, 2);
    assert!(state.complete_lifecycle);

    let (_, checkpoint) = observe(Some(&initial), &active, 2, "2023-11-14T22:13:21Z", true)
        .unwrap()
        .unwrap();
    assert_eq!(checkpoint.kind, UsageEventKind::Checkpoint);

    let paused = Observation {
        revision: 12,
        status: Status::Paused,
        has_runtime: false,
        ..updated
    };
    let (baseline, event) = rebaseline(&state, &paused, 3, "2023-11-14T22:13:40Z")
        .unwrap()
        .unwrap();
    assert_eq!(event.kind, UsageEventKind::Baseline);
    assert_eq!(event.started_at, 1_700_000_020);
    assert_eq!(event.ended_at, 1_700_000_020);
    assert_eq!(baseline.totals, UsageTotals::default());
    assert!(!baseline.complete_lifecycle);

    assert_eq!(
        observe(Some(&baseline), &paused, 3, "2023-11-14T22:13:50Z", true),
        Ok(None)
    );
    let funded =
        observe_funded_checkpoint(Some(&baseline), &paused, 3, "2023-11-14T22:13:50Z").unwrap();
    let (capture_state, capture) =
        observe_capture_checkpoint(Some(&baseline), &paused, 3, "2023-11-14T22:13:50Z")
            .unwrap()
            .unwrap();
    assert_eq!(funded, Some((capture_state, capture.clone())));
    assert_eq!(capture.kind, UsageEventKind::Checkpoint);
    assert_eq!(capture.revision, 4);
    assert_eq!(capture.ended_at, 1_700_000_030);
    assert_eq!(capture.quantity, UsageTotals::default());
}

#[test]
fn configured_capacity_requires_ordered_nonzero_dimensions() {
    use cma_usage::{
        admission::{AdmissionCeilings, ExistingReserve},
        capacity_bounds::{CapacityBounds, RequestedCapacity},
        limits::CountLimit,
    };
    let valid = CapacityBounds::new(1, 2, 3, 4).unwrap();
    assert_eq!(
        (
            valid.min_cpu_millis,
            valid.max_cpu_millis,
            valid.min_memory_mib,
            valid.max_memory_mib
        ),
        (1, 2, 3, 4)
    );
    assert!(
        matches!(CapacityBounds::new(1, 2, 4, 3), Err(cma_types::CoreError::InvalidRequest(ref message)) if message == "capacity bounds require ordered, non-zero CPU and memory limits")
    );
    assert_eq!(
        RequestedCapacity::new(4, 0),
        Err(cma_types::CoreError::InvalidRequest(
            "resource capacity must have non-zero CPU and memory".into(),
        )),
    );
    assert_eq!(CountLimit::new(None).unwrap().maximum(), None);
    assert_eq!(
        CountLimit::new(Some(0)),
        Err(cma_types::CoreError::InvalidRequest(
            "a configured count limit must be greater than zero".into(),
        )),
    );
    let policy = AdmissionCeilings {
        retained_homes: Some(2),
        active_sessions: Some(4),
        existing_reserve: ExistingReserve {
            retained_homes: Some(2),
            active_sessions: Some(5),
        },
        ..AdmissionCeilings::default()
    };
    assert_eq!(
        policy.validate(),
        Err(cma_types::StoreError::Malformed(
            "existing reserve exceeds its ceiling".into(),
        )),
    );
    assert!(AdmissionCeilings {
        active_sessions: None,
        ..policy
    }
    .validate()
    .is_ok());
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

#[test]
fn billing_authority_preserves_zero_legacy_and_rejects_other_authority() {
    use cma_usage::billing_authority::{
        AuthorityError, AuthorityObservation, BillingEpoch, BillingMode,
    };

    assert_eq!(BillingEpoch::try_from(-1), Err(AuthorityError::Malformed));
    assert_eq!(
        AuthorityObservation::Absent.require_legacy_compatible(),
        Ok(())
    );
    let zero = BillingEpoch::try_from(0).unwrap();
    assert_eq!(
        AuthorityObservation::Retained {
            epoch: zero,
            mode: BillingMode::Legacy
        }
        .require_legacy_compatible(),
        Ok(())
    );
    for (epoch, mode) in [
        (0, BillingMode::External),
        (1, BillingMode::Legacy),
        (i64::MAX, BillingMode::Legacy),
    ] {
        let observation = AuthorityObservation::Retained {
            epoch: BillingEpoch::try_from(epoch).unwrap(),
            mode,
        };
        assert_eq!(
            observation.require_legacy_compatible(),
            Err(AuthorityError::UnsupportedExecution)
        );
    }
}

#[test]
fn completeness_refuses_a_missing_predecessor_after_the_first_revision() {
    use cma_usage::completeness_contract::{Number, Statement};

    let original = serde_json::from_str(include_str!(
        "fixtures/cma_minute_completeness_v1/positive-empty-set.canonical.json"
    ))
    .unwrap();
    let mut statement = Statement::from_value(original).unwrap();
    assert_eq!(statement.validate(), Ok(()));
    statement.revision = Number(2);
    assert_eq!(statement.validate(), Err("invalid_statement_predecessor"));
    statement.previous_statement_digest = Some("a".repeat(64));
    assert_eq!(statement.validate(), Ok(()));
}

#[test]
fn retained_home_limit_uses_zero_only_as_absent_deployment_cap() {
    use cma_usage::admission::AdmissionCeilings;

    let unlimited = AdmissionCeilings::default();
    assert_eq!(unlimited.effective_retained_homes(0), None);
    assert_eq!(unlimited.effective_retained_homes(12), Some(12));
    let limited = AdmissionCeilings {
        retained_homes: Some(12),
        ..unlimited
    };
    assert_eq!(limited.effective_retained_homes(0), Some(12));
    assert_eq!(limited.effective_retained_homes(10), Some(10));
    let zero = AdmissionCeilings {
        retained_homes: Some(0),
        ..limited
    };
    assert_eq!(zero.effective_retained_homes(10), Some(0));
}

#[test]
fn deployment_capacity_keeps_limits_and_saturates_stored_totals() {
    use cma_usage::{
        capacity_bounds::RequestedCapacity,
        deployment_capacity::{AvailableCapacity, DeploymentCapacity, ReservedCapacity},
    };

    let capacity = DeploymentCapacity {
        cpu_millis: 4_000,
        memory_mib: 8_192,
    };
    let reserved = ReservedCapacity {
        resources: 1,
        cpu_millis: 3_000,
        memory_mib: 2_048,
    };
    assert!(capacity.admits(reserved, RequestedCapacity::new(1_000, 6_144).unwrap()));
    assert!(!capacity.admits(reserved, RequestedCapacity::new(1_000, 6_145).unwrap()));
    let over = ReservedCapacity {
        cpu_millis: 4_001,
        ..reserved
    };
    assert_eq!(
        capacity.available_after(over),
        AvailableCapacity {
            cpu_millis: 0,
            memory_mib: 6_144
        }
    );

    let mut total = ReservedCapacity {
        resources: 3,
        cpu_millis: u64::MAX,
        memory_mib: 3,
    };
    total.include(RequestedCapacity::new(1_000, 10).unwrap());
    assert_eq!(
        total,
        ReservedCapacity {
            resources: 4,
            cpu_millis: u64::MAX,
            memory_mib: 13
        }
    );
}

#[test]
fn turn_accounting_preserves_rates_liability_and_stop_order() {
    use cma_usage::budget::{BudgetError, BudgetPolicy, TurnReservation};

    let policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    assert_eq!(policy.value_usage(2, 3), Ok(13));
    assert_eq!(
        policy.value_usage(i64::MAX as u64, 0),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(policy.require_turn_headroom(25), Ok(()));
    assert_eq!(
        policy.require_turn_headroom(26),
        Err(BudgetError::TurnExhausted)
    );
    let mut turn = TurnReservation::new(policy.clone(), 100);
    assert_eq!(turn.reserved_units, 30);
    assert!(!turn.final_usage_known);
    assert_eq!(turn.settlement_debit(), 30);
    assert_eq!(turn.stop_reason(110), None);
    assert_eq!(turn.stop_reason(111), Some(BudgetError::Unavailable));
    let snapshot = turn.clone();
    assert_eq!(turn.observe(13, 0, 99), Err(BudgetError::Unavailable));
    assert_eq!(turn, snapshot);
    assert_eq!(turn.observe(13, 0, 100), Ok(()));
    assert_eq!(turn.observed, 26);
    assert_eq!(turn.stop_reason(120), Some(BudgetError::TurnExhausted));
    turn.final_usage_known = true;
    assert_eq!(turn.settlement_debit(), 26);

    let mut live = TurnReservation::new(policy.clone(), 100);
    assert_eq!(live.observe(12, 0, 100), Ok(()));
    let tighter = BudgetPolicy {
        turn_limit: 29,
        max_unobserved_units: 5,
        ..policy
    };
    assert_eq!(live.revalidate(&tighter), Err(BudgetError::TurnExhausted));
    assert_eq!(live.policy.turn_limit, 29);
    assert_eq!(live.policy.max_unobserved_units, 5);
    assert_eq!(live.reserved_units, 30);
}

#[test]
fn platform_budget_policy_preserves_period_and_threshold_boundaries() {
    use cma_usage::budget::{BudgetError, CloudSpendPolicy, PlatformBudgetPolicy, SpendLevels};

    let cloud = CloudSpendPolicy {
        run_rate_units_per_day: 1,
        max_observation_age_seconds: 0,
    };
    assert_eq!(cloud.validate(), Err(BudgetError::InvalidPolicy));
    let mut policy = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "2026-08-23T01:02:03Z".into(),
        period_end: "2026-08-23T01:02:05Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: None,
    };
    assert_eq!(policy.period_bounds(), Ok((1_787_446_923, 1_787_446_925)));
    assert_eq!(
        PlatformPeriodLedger::open(&policy, 7),
        Ok(PlatformPeriodLedger {
            period_start: 1_787_446_923,
            period_end: 1_787_446_925,
            settings_revision: 7,
            spent: 0,
            reserved: 0,
            adjustments: 0,
            cloud: None,
            closures: vec![],
            evaluated_at: 0,
            revision: 0,
        }),
    );
    assert_eq!(
        policy.levels(),
        Ok(SpendLevels {
            warning: 80,
            stop: 90,
            disposable: 83,
        })
    );
    assert_eq!(policy.validate(), Ok(()));
    policy.warning_percent = 90;
    assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy));
    std::mem::swap(&mut policy.period_start, &mut policy.period_end);
    assert_eq!(policy.period_bounds(), Err(BudgetError::InvalidPolicy));
    assert_eq!(
        PlatformPeriodLedger::open(&policy, 7),
        Err(BudgetError::InvalidPolicy)
    );
}

#[test]
fn period_accounting_preserves_cloud_binding_and_liability() {
    use cma_usage::budget::{
        BudgetError, CloudObservation, CloudSpendPolicy, PlatformBudgetPolicy,
    };

    let policy = PlatformBudgetPolicy {
        period_cap: 101,
        period_start: "1970-01-01T00:00:10Z".into(),
        period_end: "1970-01-01T00:01:40Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: Some(CloudSpendPolicy {
            run_rate_units_per_day: 1,
            max_observation_age_seconds: 10,
        }),
    };
    let mut ledger = cma_usage::budget::PlatformPeriodLedger::open(&policy, 1).unwrap();
    ledger.spent = 5;
    ledger.reserved = 3;
    ledger.adjustments = 1;
    assert_eq!(
        ledger.cloud_committed(&policy, 30),
        Err(BudgetError::Unavailable)
    );
    ledger
        .record_cloud(CloudObservation {
            observed_through: 20,
            units: 4,
            recorded_at: 22,
            settings_revision: 1,
        })
        .unwrap();
    assert_eq!(ledger.cloud_committed(&policy, 30), Ok(5));
    assert_eq!(
        ledger.cloud_committed(&policy, 31),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(ledger.committed(&policy, 30), Ok(14));
    let before = ledger.clone();
    assert_eq!(ledger.release(4), Err(BudgetError::Unavailable));
    assert_eq!(
        ledger.settle(2, i64::MAX as u64),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(
        ledger.retain(i64::MAX as u64),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(ledger, before);
    assert_eq!(ledger.settle(2, 4), Ok(()));
    assert_eq!(
        (ledger.reserved, ledger.spent, ledger.adjustments),
        (1, 9, 1)
    );
    assert_eq!(ledger.retain(2), Ok(()));
    assert_eq!(ledger.release(1), Ok(()));
    assert_eq!((ledger.reserved, ledger.spent), (2, 9));

    let mut fresh_through_end = policy.clone();
    fresh_through_end
        .cloud
        .as_mut()
        .unwrap()
        .max_observation_age_seconds = 100;
    let original = before;
    let mut allowed = original.clone();
    assert_eq!(
        allowed.reserve_commitment(&fresh_through_end, 1, 1, 99),
        Ok(vec![])
    );
    assert_eq!(allowed.reserved, 4);
    let mut expired = original.clone();
    let refusal = expired
        .reserve_commitment(&fresh_through_end, 1, 1, 100)
        .unwrap_err();
    assert_eq!(refusal.reason, BudgetError::Unavailable);
    assert_eq!(expired, original);
}

#[test]
fn capacity_bounds_refuse_cpu_before_memory() {
    use cma_usage::{
        capacity_bounds::{CapacityBounds, CapacityDimension, OutOfBounds, RequestedCapacity},
        limits::CountLimit,
    };

    let bounds = CapacityBounds::new(250, 4_000, 512, 8_192).unwrap();
    assert_eq!(
        bounds.check(RequestedCapacity::new(249, 511).unwrap()),
        Err(OutOfBounds {
            dimension: CapacityDimension::CpuMillis,
            requested: 249,
            minimum: 250,
            maximum: 4_000,
        })
    );
    assert_eq!(
        bounds.check(RequestedCapacity::new(250, 511).unwrap()),
        Err(OutOfBounds {
            dimension: CapacityDimension::MemoryMib,
            requested: 511,
            minimum: 512,
            maximum: 8_192,
        })
    );
    assert_eq!(
        bounds.check(RequestedCapacity::new(4_000, 8_192).unwrap()),
        Ok(())
    );
    assert!(CountLimit::new(Some(3)).unwrap().admits(2, 1));
    assert!(!CountLimit::new(Some(3)).unwrap().admits(u32::MAX, 1));
    assert!(CountLimit::new(None).unwrap().admits(u32::MAX, 1));
}

#[test]
fn completeness_validates_the_canonical_uuid_grammar() {
    use cma_usage::completeness_contract::Statement;

    let original = serde_json::from_str(include_str!(
        "fixtures/cma_minute_completeness_v1/positive-empty-set.canonical.json"
    ))
    .unwrap();
    let mut statement = Statement::from_value(original).unwrap();
    statement.statement_id = "abcdefab-1234-4cde-acde-0123456789ab".into();
    assert_eq!(statement.validate(), Ok(()));
    for invalid in [
        "abcdefab-1234-5cde-acde-0123456789ab",
        "abcdefab-1234-4cde-7cde-0123456789ab",
        "ABCDEFAB-1234-4cde-acde-0123456789ab",
        "abcdefab12344cdeacde0123456789ab",
        "{abcdefab-1234-4cde-acde-0123456789ab}",
        "abcdefab-1234-4cde-acde-0123456789ag",
    ] {
        statement.statement_id = invalid.into();
        assert_eq!(statement.validate(), Err("invalid_statement_identity"));
    }
}

#[test]
fn owner_liability_retains_exact_overage_and_preserves_state_on_overflow() {
    use cma_usage::budget::{BudgetError, BudgetPolicy, OwnerBudget, TurnReservation};

    let policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let mut turn = TurnReservation::new(policy, 100);
    turn.observed = 28;
    let mut owner = OwnerBudget {
        day: 11,
        spent: 5,
        reserved: 40,
        token_units: Some([2, 3]),
        day_timezone: None,
    };
    assert_eq!(owner.retain_observed_liability(&mut turn), Ok(()));
    assert_eq!(
        (owner.reserved, turn.reserved_units, owner.spent),
        (42, 32, 5)
    );

    owner.reserved = i64::MAX as u64;
    turn.observed = 29;
    let before = (owner.clone(), turn.clone());
    assert_eq!(
        owner.retain_observed_liability(&mut turn),
        Err(BudgetError::Unavailable)
    );
    assert_eq!((owner, turn), before);
}

#[test]
fn period_cloud_recording_preserves_period_and_replaces_equal_observation() {
    use cma_usage::budget::{BudgetError, CloudObservation, PlatformPeriodLedger};

    let mut ledger = PlatformPeriodLedger {
        period_start: 10,
        period_end: 100,
        settings_revision: 10,
        spent: 5,
        reserved: 3,
        adjustments: 1,
        cloud: Some(CloudObservation {
            observed_through: 20,
            units: 4,
            recorded_at: 22,
            settings_revision: 1,
        }),
        closures: vec![],
        evaluated_at: 30,
        revision: 1,
    };
    let original = ledger.clone();
    let observation = CloudObservation {
        observed_through: 101,
        units: 7,
        recorded_at: 102,
        settings_revision: 2,
    };
    assert_eq!(
        ledger.record_cloud(observation),
        Err(BudgetError::InvalidPolicy)
    );
    assert_eq!(ledger, original);

    let observation = CloudObservation {
        observed_through: 19,
        units: 7,
        recorded_at: 25,
        settings_revision: 2,
    };
    assert_eq!(ledger.record_cloud(observation.clone()), Ok(()));
    assert_eq!(ledger, original);
    let equal_timestamp = CloudObservation {
        observed_through: 20,
        ..observation
    };
    assert_eq!(ledger.record_cloud(equal_timestamp.clone()), Ok(()));
    assert_eq!(
        ledger,
        PlatformPeriodLedger {
            cloud: Some(equal_timestamp),
            ..original
        }
    );
}

#[test]
fn platform_admission_preserves_order_and_ledger_on_refusal() {
    use cma_usage::budget::{
        BudgetError, Closure, ClosureReason, CloudObservation, CloudSpendPolicy,
        PlatformBudgetPolicy, PlatformPeriodLedger,
    };

    let mut policy = PlatformBudgetPolicy {
        period_cap: 100,
        period_start: "1970-01-01T00:00:10Z".into(),
        period_end: "1970-01-01T00:01:40Z".into(),
        warning_percent: 80,
        stop_percent: 90,
        protected_reserve: 4,
        lag_allowance: 3,
        cloud: Some(CloudSpendPolicy {
            run_rate_units_per_day: 1,
            max_observation_age_seconds: 10,
        }),
    };
    let mut ledger = PlatformPeriodLedger::open(&policy, 1).unwrap();
    ledger.cloud = Some(CloudObservation {
        observed_through: 20,
        units: 82,
        recorded_at: 20,
        settings_revision: 1,
    });
    let entered = ledger.reserve_commitment(&policy, 2, 1, 20).unwrap();
    assert_eq!(
        entered,
        vec![Closure {
            reason: ClosureReason::SpendWarning,
            since: 20,
            settings_revision: 2,
            committed_at_entry: 83,
        }]
    );
    assert_eq!(ledger.reserved, 1);
    assert_eq!(ledger.settings_revision, 2);

    ledger.closures.clear();
    let before = ledger.clone();
    let refusal = ledger.reserve_commitment(&policy, 3, 0, 20).unwrap_err();
    assert_eq!(refusal.reason, BudgetError::PlatformExhausted);
    assert_eq!(
        refusal.closures,
        vec![
            Closure {
                reason: ClosureReason::SpendStop,
                since: 20,
                settings_revision: 3,
                committed_at_entry: 83,
            },
            Closure {
                reason: ClosureReason::SpendWarning,
                since: 20,
                settings_revision: 3,
                committed_at_entry: 83,
            }
        ]
    );
    assert_eq!(ledger, before);

    ledger.closures = vec![refusal.closures[0].clone()];
    policy.period_end.clear();
    let before = ledger.clone();
    let refusal = ledger.reserve_commitment(&policy, 9, 1, 100).unwrap_err();
    assert_eq!(refusal.reason, BudgetError::PlatformExhausted);
    assert!(refusal.closures.is_empty());
    assert_eq!(ledger, before);
}

#[test]
fn owner_day_transition_preserves_open_liability() {
    use cma_usage::budget::{BudgetError, BudgetPolicy, OwnerBudget, TurnReservation};

    let mut policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let mut owner = OwnerBudget::default();
    owner.reserve_liability(&policy, 31, 86_399).unwrap();
    let prior = owner.clone();
    policy.input_token_units = 4;
    assert_eq!(
        owner.reserve_liability(&policy, 1, 86_400),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(owner, prior);

    policy.input_token_units = 2;
    assert_eq!(
        owner.reserve_liability(&policy, 70, 86_400),
        Err(BudgetError::OwnerExhausted)
    );
    assert_eq!(owner, prior);
    let turn = TurnReservation::new(policy.clone(), 86_399);
    owner.settle(&turn, 86_400).unwrap();
    assert_eq!(
        owner,
        OwnerBudget {
            day: 1,
            spent: 30,
            reserved: 1,
            token_units: Some([2, 3]),
            day_timezone: Some("UTC".into()),
        }
    );

    let prior = owner.clone();
    assert_eq!(
        owner.advance(&policy, 86_399),
        Err(BudgetError::Unavailable)
    );
    policy.day_timezone = "Etc/UTC".into();
    assert_eq!(
        owner.advance(&policy, 86_400),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(owner, prior);
    policy.usage_timeout_seconds = 301;
    assert_eq!(policy.validate(), Err(BudgetError::InvalidPolicy));
}

#[test]
fn request_quotes_preserve_validation_order_and_token_units() {
    use cma_usage::budget::{BudgetError, BudgetPolicy, ModelRequest, RequestModelPolicy};

    let policy = BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    };
    let mut model = RequestModelPolicy {
        model: "model".into(),
        input_overhead_tokens: 4,
    };
    let mut request = ModelRequest {
        model: "model".into(),
        input_bytes: 5,
        max_output_tokens: 2,
        fingerprint: "0123456789abcdefABCDEF01234567890123456789abcdefABCDEF0123456789".into(),
    };
    assert_eq!(request.fingerprint.len(), 64);
    assert_eq!(model.quote(&policy, &request), Ok(24));
    request.fingerprint.replace_range(63..64, "G");
    assert_eq!(
        model.quote(&policy, &request),
        Err(BudgetError::Unavailable)
    );
    model.model.push('\u{2003}');
    assert_eq!(
        model.quote(&policy, &request),
        Err(BudgetError::InvalidPolicy)
    );
}

#[test]
fn platform_evaluation_preserves_closure_order_and_revision_fences() {
    use cma_usage::budget::{ClosureReason, CloudObservation, PlatformPeriodLedger};

    let mut policy = daily_policy();
    policy.period_cap = 100;
    policy.warning_percent = 80;
    policy.stop_percent = 90;
    policy.protected_reserve = 4;
    policy.lag_allowance = 3;
    let mut ledger = PlatformPeriodLedger::open(&policy, 1).unwrap();
    let now = ledger.period_start;
    let unavailable = ledger.evaluate(&policy, 2, now).unwrap();
    assert_eq!(
        unavailable.entered[0].reason,
        ClosureReason::MeteringUnavailable
    );
    assert_eq!(unavailable.entered[0].committed_at_entry, 0);
    ledger.cloud = Some(CloudObservation {
        observed_through: now,
        units: 83,
        recorded_at: now,
        settings_revision: 2,
    });
    let persisted = ledger.clone();
    let preview = ledger.admission_state(&policy, 2, now).unwrap();
    assert_eq!(ledger, persisted);
    assert_eq!(
        preview,
        PlatformAdmissionState {
            configured: true,
            operator_control: OperatorAdmissionState::Open,
            closures: vec![
                Closure {
                    reason: ClosureReason::MeteringUnavailable,
                    since: 1_700_000_000,
                    settings_revision: 2,
                    committed_at_entry: 0,
                },
                Closure {
                    reason: ClosureReason::SpendWarning,
                    since: 1_700_000_000,
                    settings_revision: 2,
                    committed_at_entry: 83,
                },
                Closure {
                    reason: ClosureReason::SpendStop,
                    since: 1_700_000_000,
                    settings_revision: 2,
                    committed_at_entry: 83,
                },
            ],
        },
    );
    let evaluated = ledger.evaluate(&policy, 2, now).unwrap();
    assert_eq!(evaluated.lifted, vec![ClosureReason::MeteringUnavailable]);
    assert_eq!(
        evaluated
            .entered
            .iter()
            .map(|closure| closure.reason)
            .collect::<Vec<_>>(),
        vec![ClosureReason::SpendWarning, ClosureReason::SpendStop],
    );
    ledger.cloud.as_mut().unwrap().units = 0;
    assert!(!ledger.evaluate(&policy, 2, now).unwrap().changed());
    let lifted = ledger.evaluate(&policy, 3, now).unwrap();
    assert!(lifted.changed());
    assert_eq!(lifted.entered, vec![]);
    assert_eq!(
        lifted.lifted,
        vec![ClosureReason::SpendWarning, ClosureReason::SpendStop]
    );
    assert!(ledger.closures.is_empty());
    assert_eq!(ledger.settings_revision, 3);
    assert_eq!(ledger.evaluated_at, now);
}

mod retained_parent_view;
#[test]
fn measured_binding_overlap_uses_the_whole_minute_cohort() {
    use cma_usage::{
        sandbox_metrics::Range,
        sandbox_usage_evidence::measured_rules::{
            binding_validation, measured_bindings_disjoint, BindingIssue, BindingObservation,
            MeasuredBindingClaim,
        },
    };
    let minute = Range { from: 0, to: 60 };
    let own = MeasuredBindingClaim {
        id: "owner",
        sandbox: "sandbox",
        physical_key: "device",
        range: minute,
    };
    let foreign = MeasuredBindingClaim {
        id: "foreign",
        sandbox: "other",
        ..own
    };
    let next_minute = MeasuredBindingClaim {
        range: Range { from: 60, to: 90 },
        ..foreign
    };
    assert!(measured_bindings_disjoint(&[], "sandbox", minute));
    assert!(measured_bindings_disjoint(&[own], "sandbox", minute));
    assert!(measured_bindings_disjoint(
        &[own, next_minute, own],
        "sandbox",
        minute
    ));
    assert!(!measured_bindings_disjoint(
        &[next_minute, foreign, own],
        "sandbox",
        minute
    ));
    assert!(!measured_bindings_disjoint(
        &[own, foreign, next_minute],
        "sandbox",
        minute
    ));

    let row = BindingObservation {
        claim: own,
        revision: 1,
        schema_version: 1,
        proof_version: 1,
        valid_from: 0,
        valid_until: Some(60),
        owner: "owner",
        previous_equal: None,
    };
    let outside = BindingObservation {
        claim: foreign,
        owner: "other-owner",
        ..row
    };
    let validate =
        |rows: &[BindingObservation<'_>]| binding_validation(rows, "sandbox", "owner", minute);
    let wrong_owner = BindingObservation {
        owner: "other-owner",
        ..row
    };
    let repeated = BindingObservation {
        previous_equal: Some(true),
        ..row
    };
    let changed = BindingObservation {
        previous_equal: Some(false),
        ..row
    };
    let empty = BindingObservation {
        claim: MeasuredBindingClaim { id: "", ..own },
        revision: 0,
        ..row
    };
    let revision = BindingObservation {
        revision: 0,
        schema_version: 0,
        ..row
    };
    let schema = BindingObservation {
        schema_version: 2,
        proof_version: 2,
        ..row
    };
    let proof = BindingObservation {
        proof_version: 2,
        valid_from: 61,
        ..row
    };
    let reversed = BindingObservation {
        valid_from: 61,
        ..wrong_owner
    };

    assert!(validate(&[]).is_ok());
    assert!(validate(&[row, repeated]).is_ok());
    assert!(validate(&[
        row,
        BindingObservation {
            claim: next_minute,
            ..outside
        }
    ])
    .is_ok());
    assert!(matches!(
        validate(&[row, outside]),
        Err(BindingIssue::Overlap)
    ));
    assert!(matches!(
        validate(&[outside, row]),
        Err(BindingIssue::Overlap)
    ));

    // Even when the first two rows overlap, the first invalid input wins.
    assert!(matches!(
        validate(&[outside, row, empty]),
        Err(BindingIssue::EmptyId)
    ));
    assert!(matches!(
        validate(&[outside, row, revision]),
        Err(BindingIssue::Revision)
    ));
    assert!(matches!(
        validate(&[outside, row, schema]),
        Err(BindingIssue::Schema)
    ));
    assert!(matches!(
        validate(&[outside, row, proof]),
        Err(BindingIssue::Proof)
    ));
    assert!(matches!(
        validate(&[outside, row, reversed]),
        Err(BindingIssue::Reversed)
    ));
    assert!(matches!(
        validate(&[outside, row, wrong_owner, empty]),
        Err(BindingIssue::Owner)
    ));
    assert!(matches!(
        validate(&[outside, row, changed, empty]),
        Err(BindingIssue::Duplicate)
    ));
    assert!(matches!(
        validate(&[empty, wrong_owner]),
        Err(BindingIssue::EmptyId)
    ));
    assert!(matches!(
        validate(&[wrong_owner, empty]),
        Err(BindingIssue::Owner)
    ));
}

#[test]
fn opening_delivery_keeps_the_held_fence_and_exact_wire_dispositions() {
    use cma_usage::{opening_delivery::*, opening_replay::OpeningClaim};

    let mut previous = PreviousDelivery {
        destination: "original",
        status: DeliveryStatus::Held,
        generation: 1,
        reason: Some("invalid_contract"),
        has_receipt: false,
        sequence: 1,
        part: Some(-1),
        kind: Some("stream_open"),
    };
    assert!(matches!(delivery_claim(Some(&previous), "other", false), DeliveryClaim::Skip));
    assert!(matches!(delivery_claim(Some(&previous), "original", true), DeliveryClaim::Skip));
    let DeliveryClaim::Claim(lease) = delivery_claim(Some(&previous), "original", false) else {
        panic!("a refused opening should recover");
    };
    assert_eq!(lease.generation, 2);
    assert_eq!(lease.status, DeliveryStatus::Held);
    assert_eq!(lease.pause_seconds, 30);
    assert_eq!(lease.reason, Some("opening_replay"));
    assert_eq!(lease.opening, OpeningClaim::ReplayAfter(30));
    previous.generation = 4;
    assert!(matches!(delivery_claim(Some(&previous), "original", false), DeliveryClaim::Skip));
    previous.reason = Some("opening_replay");
    let DeliveryClaim::Claim(lease) = delivery_claim(Some(&previous), "original", false) else {
        panic!("an uncertain last send needs a receipt read");
    };
    assert_eq!(lease.generation, 5);
    assert_eq!(lease.status, DeliveryStatus::Held);
    assert_eq!(lease.opening, OpeningClaim::ReceiptOnly);
    assert_eq!(lease.pause_seconds, 0);
    let lookup = opening_next_action::<u64>(lease.opening, false, Ok(None));
    assert!(matches!(lookup, ReceiptAction::Refuse(TransportError::MissingFinalReceipt)));
    let lookup = opening_next_action::<u64>(lease.opening, false, Err(TransportError::Unavailable));
    assert!(matches!(lookup, ReceiptAction::Refuse(TransportError::Unavailable)));
    assert!(matches!(opening_next_action(lease.opening, false, Ok(Some(9))), ReceiptAction::Use(9)));
    assert!(matches!(opening_next_action(lease.opening, true, Ok(Some(9))), ReceiptAction::Audit(9)));
    assert!(matches!(opening_next_action::<u64>(OpeningClaim::ReplayAfter(30), false, Ok(None)),
        ReceiptAction::CheckCursorAndSubmit));
    assert!(matches!(event_disposition::<u64>(Err(TransportError::MissingFinalReceipt)),
        EventDisposition::Hold("outcome_unknown")));
    assert!(matches!(event_disposition::<u64>(Err(TransportError::Unavailable)),
        EventDisposition::Retry { delay: None, reason: "outcome_unknown" }));
    assert!(matches!(event_disposition::<u64>(Err(TransportError::Invalid)),
        EventDisposition::Hold("invalid_response")));
    for mode in [OpeningClaim::ReplayAfter(30), OpeningClaim::ReceiptOnly] {
        let retry = delivery_finish::<u64>(mode, DeliveryOutcome::Retry {
            seconds: 81, reason: "outcome_unknown",
        });
        assert_eq!(retry.claimed_status, DeliveryStatus::Held);
        assert_eq!(retry.status, DeliveryStatus::Held);
        assert_eq!(retry.reason, Some("opening_replay"));
        assert_eq!(retry.seconds, 81);
        let end = delivery_finish::<u64>(mode, DeliveryOutcome::Hold("outcome_unknown"));
        assert_eq!(end.status, DeliveryStatus::Held);
        assert_eq!(end.reason, Some("outcome_unknown"));
        assert_eq!(end.seconds, 0);
    }
    let normal = delivery_finish::<u64>(OpeningClaim::Ordinary, DeliveryOutcome::Retry {
        seconds: 0, reason: "outcome_unknown",
    });
    assert_eq!(normal.status, DeliveryStatus::Pending);
    assert_eq!(normal.seconds, 1);
    let code = Some("produced_at_in_future");
    let path = ["usage-events"];
    assert_eq!(event_rejection(400, true, &path, code), Some(TransportError::ProducedAtInFuture));
    assert_eq!(event_rejection(400, true, &path, Some("invalid_request")), Some(TransportError::InvalidRequest));
    assert_eq!(event_rejection(400, true, &path, None), Some(TransportError::Invalid));
    assert_eq!(event_rejection(400, false, &path, code), None);
    assert_eq!(event_rejection(409, true, &path, code), None);
    assert_eq!(event_rejection(400, true, &["usage-events", "extra"], code), None);
    assert_eq!(event_rejection(400, true, &["usage-completeness"], code), None);
}

#[cfg(feature = "reporting")]
#[test]
fn nyxid_object_keeps_named_fields_and_rejects_arrays_and_duplicates() {
    use cma_usage::nyxid_object::NyxIdObject;

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Refusal {
        error: String,
    }

    let valid = serde_json::from_str::<NyxIdObject<Refusal>>(
        r#"{"error":"produced_at_in_future"}"#,
    ).unwrap();
    assert_eq!(valid.0.error, "produced_at_in_future");
    for malformed in [
        r#"["produced_at_in_future"]"#,
        r#"{"error":"produced_at_in_future","error":"invalid_request"}"#,
        r#"{"error":"produced_at_in_future","extra":true}"#,
        r#"{"error":null}"#,
        r#"{}"#,
        r#"null"#,
    ] {
        assert!(serde_json::from_str::<NyxIdObject<Refusal>>(malformed).is_err());
    }
}
