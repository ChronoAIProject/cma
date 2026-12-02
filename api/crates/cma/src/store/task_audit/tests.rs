use super::*;
use report::Entry;

fn assert_release_gauge(metrics: &str, name: &str, value: i64) {
    let expected = format!("cma_task_cohort_{name}{{window=\"release\"}} {value}");
    assert!(
        metrics.lines().any(|line| line == expected),
        "missing {expected} in {metrics}"
    );
}

#[tokio::test(start_paused = true)]
async fn timeout_logs_completed_and_active_phase_timings() {
    use std::sync::{Arc, Mutex};
    use tracing::instrument::WithSubscriber as _;

    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let output = Output::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(move || writer.clone())
        .finish();

    let result = timing::sample(async |timing| {
        tokio::time::sleep(Duration::from_millis(20)).await;
        timing.enter(Phase::TerminalEvidence);
        measure_evidence_read(
            EvidenceRead::LegacyScan,
            tokio::time::sleep(Duration::from_millis(30)),
        )
        .await;
        measure_evidence_read(
            EvidenceRead::Agent,
            tokio::time::sleep(Duration::from_millis(25)),
        )
        .await;
        measure_evidence_read(EvidenceRead::Agent, std::future::pending::<Result<()>>()).await
    })
    .with_subscriber(subscriber)
    .await;

    assert_eq!(result, Err("timeout"));
    let log: serde_json::Value = serde_json::from_slice(&output.0.lock().unwrap()).unwrap();
    let fields = &log["fields"];
    assert_eq!(fields["event"], "task_audit_sample_timing");
    assert_eq!(fields["outcome"], "timeout");
    assert_eq!(fields["last_phase"], "TerminalEvidence");
    assert_eq!(fields["elapsed_ms"], 10_000);
    assert_eq!(fields["index_check_ms"], 20);
    assert_eq!(fields["terminal_evidence_ms"], 9_980);
    assert_eq!(fields["agent_lookup_ms"], 25);
    assert_eq!(fields["agent_lookups_completed"], 1);
    assert_eq!(fields["legacy_scan_ms"], 30);
    assert_eq!(fields["legacy_scans_completed"], 1);
    assert_eq!(fields["segmented_point_lookups_completed"], 0);
    assert_eq!(fields["legacy_integrity_point_lookups_completed"], 0);
    assert_eq!(fields["terminal_evidence_partial_kind"], "agent_lookup");
    assert_eq!(fields["terminal_evidence_partial_ms"], 9_925);
    assert!(fields["transaction_abort_ms"].is_null());
}

#[test]
fn incomplete_evidence_is_partitioned_and_private_ids_never_enter_metrics() {
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    let mut report = Report::new(selection, 1, 1000, 1000, 5);
    for result in [
        "verified_terminal",
        "receipt_terminal",
        "evidence_missing",
        "unfinished",
    ] {
        report.push(Entry {
            command_id: "private-command".into(),
            agent_id: Some("private-agent".into()),
            admitted_at: Some("2026-01-01T00:00:00Z".into()),
            status: Some("in_progress"),
            age_seconds: Some(999),
            overdue: result == "unfinished",
            result,
        });
    }
    report.push(Entry::invalid("private-invalid-command"));
    assert_eq!(report.classes.values().sum::<u64>(), report.accepted);
    assert_eq!(report.overdue, 1);
    assert_eq!(report.exceptions.len(), 3);
    let metrics = report.metrics();
    assert_release_gauge(&metrics, "classification_complete", 0);
    assert_release_gauge(&metrics, "unverified_tasks", 3);
    assert_release_gauge(&metrics, "anomalous_tasks", 2);
    assert_release_gauge(&metrics, "classification_gap_tasks", 0);
    assert_release_gauge(&metrics, "overdue_tasks", 1);
    assert!(metrics.contains("audit_tasks{window=\"release\",result=\"evidence_missing\"} 1"));
    assert!(!metrics.contains("private-"));
    let artifact = serde_json::to_value(&report).unwrap();
    assert_eq!(artifact["writes"], false);
    assert_eq!(artifact["exceptions"][0]["result"], "evidence_missing");
}

#[test]
fn classification_gap_measures_the_exported_partition_against_the_census() {
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    let mut report = Report::new(selection.clone(), 1, 1000, 1000, 0);
    let empty = report.metrics();
    for name in [
        "classification_gap_tasks",
        "unverified_tasks",
        "anomalous_tasks",
    ] {
        assert_release_gauge(&empty, name, 0);
    }
    report.push(Entry::invalid("synthetic-overcount"));
    assert_release_gauge(&report.metrics(), "classification_gap_tasks", -1);

    let mut report = Report::new(selection, 1, 1000, 1000, 1);
    let mut entry = Entry::invalid("synthetic-unexported");
    entry.result = "unexported_classification";
    report.push(entry);
    assert_release_gauge(&report.metrics(), "classification_gap_tasks", 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable MongoDB 8 replica set"]
async fn read_only_handles_never_create_schema_on_empty_database() {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_audit_empty_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let store = MongoSandboxStore::audit_handles(&client, &name);
    assert!(db.list_collection_names().await.unwrap().is_empty());
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: None,
        overdue_seconds: 60,
    };
    assert!(observe(&store, &selection).await.is_err());
    assert!(db.list_collection_names().await.unwrap().is_empty());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable MongoDB 8 replica set"]
async fn message_selection_is_snapshot_consistent_bounded_and_keeps_bad_rows() {
    use mongodb::bson::{doc, Document};
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_audit_bounds_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let commands = crate::store::durability::majority_collection::<Document>(&db, "agent_commands");
    commands
        .create_index(
            mongodb::IndexModel::builder()
                .keys(doc! {"record.receipt.admitted_at":1,"_id":1})
                .options(
                    mongodb::options::IndexOptions::builder()
                        .name(INDEX.to_string())
                        .build(),
                )
                .build(),
        )
        .await
        .unwrap();
    let row = |id: &str, kind: &str, at: &str| doc! {"_id":id,"record":{"receipt":{"admitted_at":at,"envelope":{"command":{"type":kind}}}}};
    commands
        .insert_many([
            row("bad-message", "message", "2026-01-01T00:00:00Z"),
            row("control", "interrupt", "2026-01-01T00:00:00Z"),
            row("old-message", "message", "2025-12-31T23:59:59Z"),
            row("end-exclusive", "message", "2026-01-02T00:00:00Z"),
        ])
        .await
        .unwrap();
    let store = MongoSandboxStore::audit_handles(&client, &name);
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: Some("2026-01-02T00:00:00Z".into()),
        overdue_seconds: 60,
    };
    let report = observe(&store, &selection).await.unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.classes["invalid_record"], 1);
    assert_eq!(report.exceptions[0].command_id, "bad-message");
    // Exercise the real background/cache wiring. Explicit release selection
    // publishes only the explicit release population, with no identifiers.
    let cache = crate::telemetry::task_cohort::Cache::default();
    let (stop, signal) = tokio::sync::watch::channel(false);
    let worker = crate::store::worker_observations::Observations::new(db.clone())
        .with_task_audit(cache.clone(), Some(selection.clone()))
        .spawn(signal);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if cache
                .render()
                .contains("cma_task_cohort_sample_success{window=\"release\"} 1")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(!cache.render().contains("window=\"previous_day\""));
    assert!(!cache.render().contains("bad-message"));

    // Establish a snapshot, commit a competing deletion, then run both census
    // and classification in that original snapshot. No mixed-time result.
    let mut session = client.start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .unwrap();
    commands
        .find_one(doc! {"_id":"bad-message"})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    commands
        .delete_one(doc! {"_id":"bad-message"})
        .await
        .unwrap();
    let from = layer2_core::seconds_from_rfc3339(&selection.from).unwrap();
    let raced = read(
        &store,
        &selection,
        (from, from + 86400),
        from + 100000,
        &mut session,
        &mut SampleTiming::new(),
    )
    .await
    .unwrap();
    assert_eq!(raced.accepted, 1);
    assert_eq!(raced.classes["invalid_record"], 1);
    session.abort_guarded().await.unwrap();
    assert_eq!(observe(&store, &selection).await.unwrap().accepted, 0);
    commands
        .insert_many((0..=MAX_ROWS).map(|n| row(&format!("limit-{n}"), "message", &selection.from)))
        .await
        .unwrap();
    assert!(matches!(observe(&store, &selection).await, Err("budget")));
    commands.drop_index(INDEX).await.unwrap();
    assert!(matches!(observe(&store, &selection).await, Err("database")));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable MongoDB 8 replica set"]
async fn dropping_a_qualified_collection_fails_sampling_and_retains_last_good() {
    use mongodb::bson::Document;

    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_audit_catalog_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let commands = crate::store::durability::majority_collection::<Document>(&db, "agent_commands");
    let index = mongodb::IndexModel::builder()
        .keys(doc! {"record.receipt.admitted_at":1,"_id":1})
        .options(
            mongodb::options::IndexOptions::builder()
                .name(INDEX.to_string())
                .build(),
        )
        .build();
    commands.create_index(index.clone()).await.unwrap();
    let store = MongoSandboxStore::audit_handles(&client, &name);
    let selection = Selection {
        from: "2026-01-01T00:00:00Z".into(),
        to: Some("2026-01-02T00:00:00Z".into()),
        overdue_seconds: 60,
    };
    assert_eq!(observe(&store, &selection).await.unwrap().accepted, 0);
    commands
        .insert_one(doc! {"_id":"invalid-command","record":{"receipt":{
            "admitted_at":&selection.from,"envelope":{"command":{"type":"message"}}
        }}})
        .await
        .unwrap();
    let cache = crate::telemetry::task_cohort::Cache::default();
    cache.update(
        observe(&store, &selection)
            .await
            .map(|report| report.metrics()),
    );
    let before = cache.render();
    assert_release_gauge(&before, "accepted_tasks", 1);
    assert_release_gauge(&before, "unverified_tasks", 1);
    assert_release_gauge(&before, "anomalous_tasks", 1);
    assert_release_gauge(&before, "classification_gap_tasks", 0);

    let identity = super::super::migrations::require_command_cohort_index(&db)
        .await
        .unwrap();
    let observed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    commands.drop().await.unwrap();
    let result = observe_snapshot(
        &store,
        &selection,
        observed,
        &db,
        &identity,
        &mut SampleTiming::new(),
    )
    .await;
    assert!(matches!(result, Err("database")));
    cache.update(result.map(|report| report.metrics()));
    let failed = cache.render();
    assert_release_gauge(&failed, "sample_success", 0);
    assert_release_gauge(&failed, "accepted_tasks", 1);
    assert_release_gauge(&failed, "unverified_tasks", 1);
    assert_release_gauge(&failed, "anomalous_tasks", 1);
    assert_release_gauge(&failed, "classification_gap_tasks", 0);

    commands.create_index(index).await.unwrap();
    assert!(matches!(
        observe_snapshot(
            &store,
            &selection,
            observed,
            &db,
            &identity,
            &mut SampleTiming::new(),
        )
        .await,
        Err("invalid_snapshot")
    ));
    assert_eq!(observe(&store, &selection).await.unwrap().accepted, 0);
    db.drop().await.unwrap();
}
