use super::*;
use crate::alv2::{
    evidence::{
        digest, sample_for_case,
        tests::{id, manifest, stamp},
    },
    types::{CaseClass, Execution, Row},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

fn point(nanos: i128) -> TimeWindow {
    TimeWindow::new(nanos, nanos).unwrap()
}

fn home(pvc: &str) -> Home<'_> {
    Home {
        pvc,
        bound: true,
        capacity_bytes: 68_719_476_736,
        access_mode: "RWOP",
    }
}

#[test]
fn catalog_covers_every_u5_population_and_variant() {
    let cases = cases();
    assert_eq!(cases.len(), 40);
    let rows = [
        (Row::Row816, [2, 2, 2, 1]),
        (Row::Row817, [2, 4, 2, 1]),
        (Row::Row818, [2, 5, 2, 1]),
        (Row::Row819, [1, 10, 2, 1]),
    ];
    let classes = [
        CaseClass::Sla,
        CaseClass::Fault,
        CaseClass::Conformance,
        CaseClass::Realism,
    ];
    for (row, counts) in rows {
        for (class, count) in classes.into_iter().zip(counts) {
            let entries: Vec<_> = cases
                .iter()
                .filter(|case| case.row == row && case.class == class)
                .collect();
            assert_eq!(entries.len(), count);
            assert_eq!(
                entries
                    .iter()
                    .map(|entry| entry.variant)
                    .collect::<BTreeSet<_>>()
                    .len(),
                count
            );
            if class == CaseClass::Fault {
                assert!(entries
                    .iter()
                    .all(|entry| !entry.expected_fault_kinds.is_empty()));
            }
        }
    }
}

#[test]
fn pause_requires_exact_original_bound_home_and_no_compute() {
    let mut observation = Pause {
        eligible_children: BTreeSet::from(["child-1", "child-2", "child-3"]),
        paused_children: BTreeSet::from(["child-1", "child-2", "child-3"]),
        original_compute: BTreeSet::from(["pod-old"]),
        // The scoped inventory excludes the independently identified warm spare.
        settled_owned_compute: BTreeSet::new(),
        original_pvc: "home-old",
        settled_home: home("home-old"),
        state: SandboxState::Paused,
        idle_eligible: Some(point(10)),
        admitted_at: point(11),
        e2e: Duration::from_secs(4),
    };
    assert_eq!(check_pause(&observation, true, true), Ok(()));
    observation.settled_owned_compute.insert("pod-old");
    assert_eq!(
        check_pause(&observation, false, true),
        Err(Finding::Failed("pause_original_compute_absent"))
    );
    observation.settled_owned_compute.clear();
    observation.settled_home = home("home-replacement");
    assert_eq!(
        check_pause(&observation, false, true),
        Err(Finding::Failed("original_pvc_retained"))
    );
    observation.settled_home = home("home-old");
    observation.idle_eligible = None;
    assert_eq!(
        check_pause(&observation, true, true),
        Err(Finding::Blocked("idle_eligibility"))
    );
    observation.e2e += Duration::from_nanos(1);
    assert_eq!(
        check_pause(&observation, false, true),
        Err(Finding::Failed("pause_e2e"))
    );
    let idle_case = definitions()
        .iter()
        .find(|case| case.variant == "pause_three_idle")
        .unwrap();
    assert_eq!(
        validate(idle_case, Observation::Pause(&observation), false),
        Err(Finding::Blocked("idle_eligibility"))
    );
    let replay_case = definitions()
        .iter()
        .find(|case| case.variant == "operation_replay_pause_manual")
        .unwrap();
    assert_eq!(
        validate(replay_case, Observation::Pause(&observation), false),
        Err(Finding::Blocked("operation_replay_witness"))
    );
}

#[test]
fn recorded_pause_requires_all_sources_and_keeps_contradictory_evidence() {
    let case = definitions()
        .iter()
        .find(|case| case.variant == "pause_three_active")
        .unwrap();
    let mut manifest = manifest();
    let plan = &mut manifest.cases[0];
    plan.row_id = case.row;
    plan.variant = id(case.variant);
    plan.class = case.class;
    plan.expected_fault_kinds = case.expected_fault_kinds.to_vec();
    let sample = sample_for_case(
        &manifest,
        &digest(b"manifest"),
        &manifest.cases[0],
        id("sample"),
        &stamp("runner", "2026-01-01T00:00:00Z", Some(1), 1),
        Execution::Completed,
        id("completed"),
    )
    .unwrap();
    let result = OperationResult {
        sample,
        faults: vec![],
        reconciliation: vec![],
    };
    let observation = Pause {
        eligible_children: BTreeSet::from(["one", "two", "three"]),
        paused_children: BTreeSet::from(["one", "two", "three"]),
        original_compute: BTreeSet::from(["pod-old"]),
        settled_owned_compute: BTreeSet::from(["pod-old"]),
        original_pvc: "home",
        settled_home: home("home"),
        state: SandboxState::Paused,
        idle_eligible: None,
        admitted_at: point(1),
        e2e: Duration::from_secs(3),
    };
    assert_eq!(
        validate_recorded(case, &result, Observation::Pause(&observation), false),
        vec![
            Finding::Blocked("sandbox_independent_scope"),
            Finding::Blocked("sandbox_operator_fault_receipt"),
            Finding::Failed("pause_original_compute_absent"),
        ]
    );
}

#[test]
fn replay_expectations_pin_each_terminal_result_and_paused_followup() {
    let entries: Vec<_> = definitions()
        .iter()
        .filter_map(replay_expectation)
        .collect();
    let actual: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| {
            (
                entry.suffix,
                (entry.terminal_state, entry.followup_terminal_state),
            )
        })
        .collect();
    assert_eq!(
        actual,
        BTreeMap::from([
            ("account_erasure", ("completed", None)),
            ("pause_idle", ("paused", None)),
            ("pause_manual", ("paused", None)),
            ("retire", ("retired", None)),
            ("revive_manual", ("active", None)),
            ("revive_message", ("active", None)),
            ("update_active", ("active", None)),
            ("update_paused", ("active", Some("active"))),
        ])
    );
    for entry in entries {
        assert_eq!(entry.durable_deadline, entry.suffix != "account_erasure");
        assert_eq!(
            entry.needs_stale_authority,
            entry.suffix != "account_erasure"
        );
        assert_eq!(entry.effect_count, 1);
        assert!(!entry.superseded);
    }
}

#[test]
fn replay_groups_must_match_the_sandbox_case() {
    let case = definitions()
        .iter()
        .find(|case| case.variant == "operation_replay_update_paused")
        .unwrap();
    let mut expectation = ReplayExpectation {
        suffix: "pause_idle",
        durable_deadline: true,
        terminal_state: "active",
        superseded: false,
        effect_count: 1,
        needs_stale_authority: true,
        followup_terminal_state: Some("active"),
    };
    assert_eq!(
        validate_replay(case, &[], &expectation, &[]),
        Err(Finding::Failed("sandbox_replay_case_identity"))
    );
    expectation.suffix = "update_paused";
    assert_eq!(
        validate_replay(case, &[], &expectation, &[]),
        Err(Finding::Blocked("operation_replay_trials"))
    );
    assert_eq!(
        validate_imported_replay(case, &manifest(), &expectation, &[], Path::new(".")),
        Err(Finding::Blocked("operation_replay_trials"))
    );
}

#[test]
fn revive_keeps_original_image_and_individual_session_outcomes() {
    let data = RetainedData {
        data: "data",
        history: "history",
    };
    let mut observation = Revive {
        original_image: "image-original",
        released_default: "image-current-default",
        launched_image: "image-original",
        original_pvc: "home-original",
        settled_home: home("home-original"),
        before_data: data,
        after_data: data,
        original_sessions: BTreeMap::from([
            ("one", "session-1"),
            ("two", "session-2"),
            ("three", "session-3"),
        ]),
        child_outcomes: BTreeMap::from([
            (
                "one",
                ChildOutcome::Ready {
                    session: "session-1",
                },
            ),
            ("two", ChildOutcome::Failed),
            (
                "three",
                ChildOutcome::Ready {
                    session: "session-3",
                },
            ),
        ]),
        state: SandboxState::Active,
        e2e: Duration::from_secs(8),
    };
    assert_eq!(check_revive(&observation, true, Some("two")), Ok(()));
    observation.e2e = Duration::from_secs(345);
    assert_eq!(check_revive(&observation, true, Some("two")), Ok(()));
    observation.e2e = Duration::from_secs(481);
    assert_eq!(
        check_revive(&observation, true, Some("two")),
        Err(Finding::Failed("revive_e2e"))
    );
    observation.e2e = Duration::from_secs(8);
    assert_eq!(
        check_revive(&observation, true, Some("three")),
        Err(Finding::Failed("revive_child_session"))
    );
    observation.launched_image = observation.released_default;
    assert_eq!(
        check_revive(&observation, true, Some("two")),
        Err(Finding::Failed("revive_uses_original_image"))
    );
    observation.launched_image = observation.original_image;
    observation.after_data.history = "different-history";
    assert_eq!(
        check_revive(&observation, true, Some("two")),
        Err(Finding::Failed("revive_data_and_history"))
    );
}

fn rollback() -> Rollback<'static> {
    let authority = Authority {
        operation: "revive-original",
        fence: 7,
        generation: "pending-pod",
    };
    Rollback {
        entered: AuthorityEvent {
            authority,
            time: TimeWindow::new(10, 12).unwrap(),
            observation: "fencing",
        },
        physical_quiescence: AuthorityEvent {
            authority,
            time: TimeWindow::new(13, 15).unwrap(),
            observation: "provider-proof",
        },
        committed: AuthorityEvent {
            authority,
            time: TimeWindow::new(16, 18).unwrap(),
            observation: "mongo-commit",
        },
        consumed_proof: None,
    }
}

#[test]
fn rollback_requires_physical_proof_before_terminal() {
    let mut evidence = rollback();
    assert_eq!(check_rollback(&evidence), Ok(()));
    evidence.physical_quiescence.time = TimeWindow::new(13, 17).unwrap();
    assert_eq!(
        check_rollback(&evidence),
        Err(Finding::Blocked("physical_before_rollback_commit"))
    );
    evidence.consumed_proof = Some(ConsumedPhysicalProof {
        authority: evidence.committed.authority,
        physical_observation: "unrelated-proof",
        terminal_observation: "mongo-commit",
    });
    assert_eq!(
        check_rollback(&evidence),
        Err(Finding::Blocked("physical_before_rollback_commit"))
    );
    evidence
        .consumed_proof
        .as_mut()
        .unwrap()
        .physical_observation = "provider-proof";
    assert_eq!(check_rollback(&evidence), Ok(()));
    evidence.committed.time = TimeWindow::new(10, 11).unwrap();
    assert_eq!(
        check_rollback(&evidence),
        Err(Finding::Failed("physical_before_rollback_commit"))
    );
    evidence.committed.authority.fence = 8;
    assert_eq!(
        check_rollback(&evidence),
        Err(Finding::Failed("rollback_authority"))
    );
}

#[test]
fn message_timeout_settles_the_original_command() {
    let data = RetainedData {
        data: "marker",
        history: "history",
    };
    let mut observation = ReviveTimeout {
        original_deadline: Duration::from_secs(480),
        entered_since_admission: Elapsed {
            lower: Duration::from_secs(480),
            upper: Duration::from_secs(481),
        },
        rollback: rollback(),
        original_pvc: "home",
        settled_home: home("home"),
        before_data: data,
        after_data: data,
        state: SandboxState::Paused,
        partial_pods: BTreeSet::new(),
        partial_claims: BTreeSet::new(),
        retry_admissible: true,
        queued_command: Some("parked-command"),
        failed_command: Some("parked-command"),
        full_e2e: Duration::from_secs(482),
    };
    assert_eq!(check_revive_timeout(&observation, true), Ok(()));
    observation.failed_command = Some("other-command");
    assert_eq!(
        check_revive_timeout(&observation, true),
        Err(Finding::Failed("parked_command_explicit_failure"))
    );
    assert_eq!(
        check_paused_update_first_timeout(&observation, true, 0),
        Ok(())
    );
    assert_eq!(
        check_paused_update_first_timeout(&observation, true, 1),
        Err(Finding::Failed("update_first_timeout_clears_followup"))
    );
}

#[test]
fn paused_update_requires_two_distinct_stages_and_anchor() {
    let data = RetainedData {
        data: "data",
        history: "history",
    };
    let mut observation = Update {
        original_image: "original",
        final_image: "target",
        original_pvc: "pvc-original",
        settled_home: home("pvc-original"),
        before_data: data,
        after_data: data,
        state: SandboxState::Active,
        followup_intent_cleared: true,
        revive: Some(ReviveStage {
            operation: "revive",
            image: "original",
            active_at: point(10),
            elapsed: Duration::from_secs(6),
        }),
        update: UpdateStage {
            operation: "update",
            admitted_at: point(11),
            rollback_image: "original",
            target: "target",
            elapsed: Duration::from_secs(12),
        },
        fallback: None,
        full_e2e: Duration::from_secs(18),
    };
    assert_eq!(
        check_update(&observation, true, UpdateOutcome::TargetActive, false),
        Ok(())
    );
    observation.update.operation = "revive";
    assert_eq!(
        check_update(&observation, true, UpdateOutcome::TargetActive, false),
        Err(Finding::Failed("paused_update_distinct_original_revive"))
    );
    observation.update.operation = "update";
    observation.update.rollback_image = "current-default";
    assert_eq!(
        check_update(&observation, true, UpdateOutcome::TargetActive, false),
        Err(Finding::Failed("update_rollback_anchor"))
    );
    observation.update.rollback_image = "original";
    observation.full_e2e = Duration::from_secs(120) + Duration::from_nanos(1);
    assert_eq!(
        check_update(&observation, true, UpdateOutcome::TargetActive, false),
        Err(Finding::Blocked("update_compound_cap_interpretation"))
    );
    assert_eq!(
        check_update(&observation, true, UpdateOutcome::TargetActive, true),
        Err(Finding::Failed("update_strict_total_cap"))
    );
}

fn retirement_events() -> RetirementEvents {
    RetirementEvents {
        dispatch: point(0),
        seal: point(10_000_000),
        retiring_response: point(50_000_000),
        pods_absent: point(10_000_000_000),
        pvc_released: point(11_000_000_000),
        external_settled: point(12_000_000_000),
        retired_commit: point(24_000_000_000),
        retired_observed: point(25_000_000_000),
    }
}

#[test]
fn retire_api_and_full_settlement_use_distinct_clocks() {
    let mut events = retirement_events();
    let actual = events.measure().unwrap();
    assert_eq!(actual.api, Duration::from_millis(50));
    assert_eq!(actual.full, Duration::from_secs(25));
    let catalog = definitions()
        .iter()
        .find(|case| case.variant == "retire_active")
        .unwrap();
    assert_eq!(catalog.metrics[0].key, "api");
    assert_eq!(catalog.metrics[0].p95, actual.api);
    assert_eq!(catalog.metrics[1].key, "full");
    assert_eq!(catalog.metrics[1].p95, actual.full);
    assert_eq!(
        actual.check_predecessor_case(),
        Err(Finding::Failed("retire_fault_acceptance_lt_50ms"))
    );
    events.retiring_response = point(49_999_999);
    assert_eq!(events.measure().unwrap().check_predecessor_case(), Ok(()));
    events.retired_observed = point(25_000_000_001);
    assert_eq!(
        events.measure().unwrap().check_predecessor_case(),
        Err(Finding::Failed("retire_fault_full_le_25s"))
    );
    events.pods_absent = point(11_000_000_001);
    assert_eq!(
        events.measure(),
        Err(Finding::Failed("pod_absence_before_pvc_release"))
    );
}

#[test]
fn retirement_and_erasure_require_all_exact_debts() {
    let debt = |kind, target| Debt {
        owner: "owner",
        kind,
        target,
    };
    let expected = BTreeMap::from([
        ("key-debt", debt(DebtKind::CredentialRevoke, "key")),
        ("channel-debt", debt(DebtKind::ChannelUnbind, "binding")),
        ("home-debt", debt(DebtKind::HomeStorageRelease, "home")),
    ]);
    let mut retirement = Retirement {
        sandbox: "original-sandbox",
        owner: "owner",
        predecessor: "active",
        expected_children: BTreeSet::from(["agent"]),
        sealed_children: BTreeSet::from(["agent"]),
        slot_released_in_seal: true,
        commands_and_triggers_terminal_in_seal: true,
        runtime_rpc_before_seal: 0,
        expected_debts: expected.clone(),
        sealed_debts: expected.clone(),
        settled_debts: expected.clone(),
        original_pvc: "home",
        released_pvc: "home",
        remaining_owned_resources: BTreeSet::new(),
        remaining_original_keys: BTreeSet::new(),
        remaining_old_bindings: BTreeSet::new(),
        terminal_retired: true,
        events: retirement_events(),
    };
    assert!(check_retirement(&retirement, "active", false).is_ok());
    let mut recreation = Recreation {
        owner: "owner",
        replacement: "replacement",
        from_acceptance: Elapsed {
            lower: Duration::from_millis(300),
            upper: Duration::from_millis(301),
        },
        offset_tolerance: Duration::from_millis(2),
        admitted: true,
        replacement_intact: true,
    };
    assert_eq!(check_recreation(&retirement, &recreation), Ok(()));
    recreation.replacement = retirement.sandbox;
    assert_eq!(
        check_recreation(&retirement, &recreation),
        Err(Finding::Failed("retirement_same_owner_recreation"))
    );
    retirement.settled_debts.get_mut("key-debt").unwrap().target = "another-key";
    assert_eq!(
        check_retirement(&retirement, "active", false),
        Err(Finding::Failed("retirement_exact_external_debts"))
    );

    let mut erasure = Erasure {
        owner: "owner",
        authorized_owner: "owner",
        catalog: BTreeMap::from([
            ("outbox_debts", CatalogClass::OwnerScoped),
            (
                "agent_manager_lifecycle_migrations",
                CatalogClass::Reference,
            ),
        ]),
        expected_owner_debts: expected.clone(),
        settled_owner_debts: expected,
        remaining_owner_rows: BTreeSet::new(),
        preserved_reference_rows: true,
        preserved_other_owners: true,
        verified_closure: point(11),
        erasure_committed: point(12),
    };
    assert_eq!(check_erasure(&erasure), Ok(()));
    erasure.settled_owner_debts.remove("channel-debt");
    assert_eq!(
        check_erasure(&erasure),
        Err(Finding::Failed("erasure_exact_owner_closure"))
    );
    erasure.catalog.insert(
        "agent_manager_lifecycle_migrations",
        CatalogClass::OwnerScoped,
    );
    assert_eq!(
        check_erasure(&erasure),
        Err(Finding::Failed("erasure_catalog_classes"))
    );
}

#[test]
fn outbox_alert_and_restore_require_actual_witnesses() {
    let mut alert = OutboxAlert {
        expected_debt: "debt",
        at_threshold_age: Duration::from_secs(300),
        firing_at_threshold: false,
        older_age: Duration::from_secs(360),
        continuously_over_threshold: Elapsed {
            lower: Duration::from_secs(60),
            upper: Duration::from_secs(61),
        },
        firing_p1: true,
        alert_source: "metrics-operator",
        dead_letter_source: "outbox-majority",
        reported_dead_letter: "debt",
        terminal_debt: "debt",
        dead_letter_observed: point(9),
        terminal_observed: point(10),
        settled_and_restored: true,
    };
    assert_eq!(check_outbox_alert(&alert), Ok(()));
    alert.continuously_over_threshold.lower -= Duration::from_nanos(1);
    assert_eq!(
        check_outbox_alert(&alert),
        Err(Finding::Failed("outbox_alert_strict_threshold_and_hold"))
    );
    alert.continuously_over_threshold.lower = Duration::from_secs(60);
    alert.dead_letter_source = alert.alert_source;
    assert_eq!(
        check_outbox_alert(&alert),
        Err(Finding::Failed(
            "outbox_independent_dead_letter_and_restoration"
        ))
    );
}
