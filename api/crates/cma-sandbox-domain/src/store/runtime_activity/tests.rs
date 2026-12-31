use super::*;
use std::collections::BTreeMap;

fn proof() -> RuntimeActivityProof {
    let source = RuntimeActivitySourceContext {
        source_id: "fixture".into(),
        adapter_version: "1".into(),
        policy_id: "test".into(),
        producer_id: "test".into(),
        database_id: "fixture".into(),
        api_image: "image".into(),
        source_revision: "revision".into(),
        process_incarnation: "process-1".into(),
        serving_processes: 1,
        replica_mode: false,
        clock_uncertainty_ms: 0,
        coverage: RuntimeActivityCoverage::MemoryFixtureV1,
    };
    let first = RuntimeActivitySnapshot {
        source,
        capture_started_at_ms: 100_000,
        capture_completed_at_ms: 100_000,
        watermark: RuntimeActivityWatermark {
            seconds: 100,
            increment: 1,
        },
        storage_incarnation: "mongo-process-1".into(),
        desktop: RuntimeActivityDesktop {
            process_incarnation: "process-1".into(),
            tracking_incarnation: "tracker-1".into(),
            activity_epoch: 0,
            opening_or_open: 0,
        },
        vector: RuntimeActivityVector {
            sandbox_id: SandboxId("sandbox".into()),
            sandbox: RuntimeActivityRecord {
                id: "sandbox".into(),
                metadata_sha256: "a".repeat(64),
                revision: Some(1),
                last_seq: Some(0),
                counters: BTreeMap::new(),
                active: false,
            },
            workspaces: vec![],
            agents: vec![],
            command_orders: vec![],
            commands: vec![],
            log_heads: vec![],
            log_tails: vec![],
            desktop_leases: vec![],
        },
    };
    let mut last = first.clone();
    last.capture_started_at_ms = 1_000_000;
    last.capture_completed_at_ms = 1_000_000;
    last.watermark.seconds = 1000;
    RuntimeActivityProof {
        schema_version: 1,
        initial: first,
        final_observation: last,
    }
}

#[test]
fn proof_preserves_original_900_seconds_and_never_refreshes_at_admission() {
    let value = proof();
    value.validate_at(1_000_000).unwrap();
    value.validate_at(1_030_000).unwrap();
    assert!(value.validate_at(1_030_001).is_err());
    assert!(value.validate_at(999_999).is_err());
    let encoded = serde_json::to_vec(&value).unwrap();
    let decoded: RuntimeActivityProof = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, value);
    assert_eq!(decoded.final_observation.capture_completed_at_ms, 1_000_000);
}

#[test]
fn short_uncertain_future_gapped_or_unqualified_coverage_refuses() {
    for case in 0..9 {
        let mut value = proof();
        match case {
            0 => value.initial.capture_completed_at_ms += 1,
            1 => {
                value.initial.source.clock_uncertainty_ms = 1;
                value.final_observation.source.clock_uncertainty_ms = 1;
            }
            2 => value.final_observation.watermark.seconds = 99,
            3 => value.final_observation.source.producer_id = "replacement".into(),
            4 => value.final_observation.source.replica_mode = true,
            5 => value.final_observation.source.serving_processes = 2,
            6 => value.final_observation.source.coverage = RuntimeActivityCoverage::Unqualified,
            7 => value.final_observation.storage_incarnation = "replacement-db".into(),
            8 => value.initial.capture_completed_at_ms += 5_001,
            _ => unreachable!(),
        }
        assert!(value.validate_at(1_000_000).is_err(), "case {case}");
    }
}

#[test]
fn activity_membership_and_every_source_counter_drift_refuse() {
    for case in 0..7 {
        let mut value = proof();
        match case {
            0 => value.final_observation.vector.sandbox.active = true,
            1 => value.final_observation.desktop.opening_or_open = 1,
            2 => value.final_observation.desktop.activity_epoch = 1,
            3 => {
                value.final_observation.desktop.tracking_incarnation =
                    "evicted-and-recreated".into()
            }
            4 => {
                value
                    .final_observation
                    .vector
                    .sandbox
                    .counters
                    .insert(RuntimeActivityCounter::Desktop, Some(0));
            }
            5 => value
                .final_observation
                .vector
                .workspaces
                .push(RuntimeActivityRecord {
                    id: "created".into(),
                    metadata_sha256: "b".repeat(64),
                    revision: Some(1),
                    last_seq: None,
                    counters: BTreeMap::new(),
                    active: false,
                }),
            6 => value.final_observation.vector.sandbox.metadata_sha256 = "c".repeat(64),
            _ => unreachable!(),
        }
        assert!(value.validate_at(1_000_000).is_err(), "case {case}");
    }
}

#[test]
fn admission_compares_exact_final_context_without_rebasing_counter() {
    let value = proof();
    let mut current = value.final_observation.clone();
    current.capture_started_at_ms += 10;
    current.capture_completed_at_ms += 10;
    value.compare_current(&current, 1_000_010).unwrap();
    assert_ne!(current, value.final_observation);
    let mut later_watermark = value.clone();
    later_watermark.final_observation.watermark.increment += 1;
    later_watermark.validate_at(1_000_000).unwrap();
    assert_ne!(later_watermark, value);
    let mut drifted_storage = value.clone();
    drifted_storage.initial.storage_incarnation = "replacement".into();
    assert_ne!(drifted_storage, value);
    current.vector.sandbox.revision = Some(2);
    assert!(value.compare_current(&current, 1_000_010).is_err());
    assert_eq!(value.final_observation.vector.sandbox.revision, Some(1));
}

#[test]
fn activity_vector_matches_each_valid_collection_and_counter_state() {
    let mut value = proof();
    let vector = &mut value.final_observation.vector;
    let row = |id: &str| RuntimeActivityRecord {
        id: id.into(),
        metadata_sha256: "b".repeat(64),
        revision: Some(1),
        last_seq: Some(0),
        counters: BTreeMap::new(),
        active: false,
    };
    vector.workspaces = vec![row("workspace")];
    vector.agents = vec![row("agent-a"), row("agent-b")];
    vector.commands = vec![row("command")];
    vector.command_orders = vec![row("agent-a")];
    vector.log_heads = vec![row("agent-a")];
    vector.log_tails = vec![row("agent-b")];
    vector.desktop_leases = vec![row("desktop")];
    value.initial.vector = vector.clone();
    let accepted = &value.final_observation;
    let at = 1_000_000;
    assert_eq!(value.validate_at(at), Ok(()));
    assert_eq!(value.compare_current(accepted, at), Ok(()));
    let error = Err(SandboxStoreError::InvalidTransaction(
        "runtime activity coverage is incomplete or changed",
    ));
    let check_drift = |changed: RuntimeActivitySnapshot| {
        assert_eq!(changed.validate(), Ok(()));
        assert_eq!(value.compare_current(&changed, at), error);
        let mut drifted = value.clone();
        drifted.final_observation = changed;
        assert_eq!(drifted.validate_at(at), error);
    };
    for collection in 0..7 {
        let mut changed = accepted.clone();
        let vector = &mut changed.vector;
        let rows = match collection {
            0 => &mut vector.workspaces,
            1 => &mut vector.agents,
            2 => &mut vector.commands,
            3 => &mut vector.command_orders,
            4 => &mut vector.log_heads,
            5 => &mut vector.log_tails,
            6 => &mut vector.desktop_leases,
            _ => unreachable!(),
        };
        rows[0].metadata_sha256 = "c".repeat(64);
        check_drift(changed);
    }

    // Each changed observation is valid on its own. Both callers must still
    // refuse a strict prefix, in either direction, through the exact vector check.
    let mut shorter = accepted.clone();
    shorter.vector.desktop_leases.clear();
    check_drift(shorter);
    let mut longer = accepted.clone();
    longer.vector.agents.push(row("agent-c"));
    check_drift(longer);

    let mut changed = accepted.clone();
    changed.vector.sandbox_id = SandboxId("different".into());
    changed.vector.sandbox.id = "different".into();
    check_drift(changed);
    for counter in [None, Some(0)] {
        let mut changed = accepted.clone();
        changed
            .vector
            .sandbox
            .counters
            .insert(RuntimeActivityCounter::Desktop, counter);
        check_drift(changed);
    }

    let mut with_null = value;
    for snapshot in [&mut with_null.initial, &mut with_null.final_observation] {
        snapshot
            .vector
            .sandbox
            .counters
            .insert(RuntimeActivityCounter::Desktop, None);
    }
    assert_eq!(with_null.validate_at(at), Ok(()));
    let mut with_zero = with_null.final_observation.clone();
    with_zero
        .vector
        .sandbox
        .counters
        .insert(RuntimeActivityCounter::Desktop, Some(0));
    assert_eq!(with_zero.validate(), Ok(()));
    assert_eq!(with_null.compare_current(&with_zero, at), error);
    with_null.final_observation = with_zero;
    assert_eq!(with_null.validate_at(at), error);
}

#[test]
fn incomplete_log_context_and_duplicate_or_overflow_membership_refuse() {
    let mut value = proof();
    let agent = RuntimeActivityRecord {
        id: "agent".into(),
        metadata_sha256: "b".repeat(64),
        revision: Some(1),
        last_seq: Some(1),
        counters: BTreeMap::new(),
        active: false,
    };
    value.initial.vector.agents.push(agent.clone());
    assert!(value.initial.validate().is_err());
    value.initial.vector.log_tails.push(agent.clone());
    value.initial.validate().unwrap();
    value.initial.vector.agents.push(agent.clone());
    assert!(value.initial.validate().is_err());
    value.initial.vector.agents = vec![agent; RUNTIME_ACTIVITY_MAX_ROWS + 1];
    assert!(value.initial.validate().is_err());
}
