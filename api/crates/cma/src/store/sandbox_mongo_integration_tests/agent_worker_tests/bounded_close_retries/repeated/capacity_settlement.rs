//! Exact capacity markers use the same bounded proof as ordinary repeated retries.
use super::*;
use layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry;

mod refusals;

const THIRD: &str = "2026-09-05T00:03:00Z";
const FOURTH: &str = "2026-09-05T00:04:00Z";

async fn seeded(
    (operation, effect, historical_label): (MajorOpKind, AgentEffect, &str),
) -> Fixture {
    let mut f = Fixture::new(100).await;
    position(&mut f, operation, effect).await;
    // Keep the observed 10,001-row shape without duplicating 40 MiB of test
    // messages. Historical failures are legitimate retained, immutable rows.
    let kind = fixture::retained_failure(historical_label, "runtime_unavailable");
    let rows: Vec<_> = (f.agent.conversation.last_seq + 1..=10_000)
        .map(|seq| {
            log_document(&AgentLogEntry {
                agent_id: f.agent.id.clone(),
                seq,
                appended_at: MINUTE.into(),
                kind: kind.clone(),
            })
            .unwrap()
        })
        .collect();
    for batch in rows.chunks(200) {
        f.store.agent_log.insert_many(batch).await.unwrap();
    }
    f.agent.conversation.last_seq = 10_000;
    f.agent.revision += 1;
    let mut fields = agent_replacement_fields(&f.agent).unwrap();
    fields.insert("last_seq", 10_000_i64);
    f.change(doc! {"$set": fields, "$unset": {INTEGRITY_FIELD: ""}})
        .await;
    assert_eq!(
        f.store
            .append_agent_log(&f.agent.id, MINUTE.into(), kind)
            .await,
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    );
    let marker = proposal(&f, MINUTE, TWO_MINUTES).await;
    assert_eq!(marker.agent_logs.len(), 1);
    f.store.commit_agent_work(marker).await.unwrap();
    f.agent = f.claim(TWO_MINUTES).await;
    assert_eq!(f.agent.conversation.last_seq, 10_001);
    assert!(
        parse_integrity(&f.row().await)
            .unwrap()
            .unwrap()
            .semantic
            .valid
    );
    f
}

async fn proposal(f: &Fixture, at: &str, due: &str) -> AgentWorkMutation {
    let tail = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap();
    plan_agent_cleanup_capacity_retry(
        &f.agent,
        tail.as_ref(),
        "worker",
        f.agent.operation_lease().unwrap().op_fence,
        at,
        due,
    )
    .unwrap()
}

fn decision(metrics: &str, operation: MajorOpKind, name: &str, count: u64) {
    let line = metrics
        .lines()
        .find(|line| {
            line.starts_with("cma_agent_capacity_settlement_reads_total{")
                && line.contains(&format!(
                    "worker_step=\"{}\"",
                    ScanCaller::CapacitySettlement(operation).worker_step()
                ))
                && line.contains(&format!("decision=\"{name}\""))
        })
        .unwrap_or_else(|| panic!("missing {name}: {metrics}"));
    assert!(line.ends_with(&format!(" {count}")), "{line}");
}

async fn warm(f: &mut Fixture) {
    f.store
        .commit_agent_work(proposal(f, TWO_MINUTES, THIRD).await)
        .await
        .unwrap();
    f.agent = f.claim(THIRD).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn capacity_settlement_10001_rows_matches_full_snapshot_with_bounded_reads() {
    for (operation, effect, historical_label) in CLEANUP_CASES {
        for conflict in [false, true] {
            let mut f = seeded((operation, effect, historical_label)).await;
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let metrics = recorder.handle();
            let admin =
                Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
                    .await
                    .unwrap();
            let mut total_scans = [0; 4];
            for attempt in 0..3 {
                let seconds = seconds_from_rfc3339(TWO_MINUTES).unwrap() + attempt * 60;
                let at = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
                let due = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds + 60));
                if attempt > 0 {
                    f.agent = f.claim(&at).await;
                }
                let mutation = proposal(&f, &at, &due).await;
                assert!(mutation.agent_logs.is_empty());
                let original = f.row().await;
                f.store = f.store.with_bounded_close_retries(false);
                let baseline = reads::isolated_test(async {
                    f.store.commit_agent_work(mutation.clone()).await.unwrap();
                    reads::snapshot(AGENT_LOG)
                })
                .await;
                let expected = f.row().await;
                f.reset(original).await;
                f.store = f.store.with_bounded_close_retries(true);
                if conflict {
                    admin.database("admin").run_command(doc! {"configureFailPoint": "failCommand",
                        "mode": {"times": 1}, "data": {"failCommands": ["update"], "appName": &f.app,
                        "errorCode": 112, "errorLabels": ["TransientTransactionError"]}}).await.unwrap();
                }
                let before_attempts = f.attempts.load(Ordering::SeqCst);
                let observation = metrics::set_default_local_recorder(&recorder);
                let (scan, bounded) = scans::isolated_test(reads::isolated_test(async {
                    f.store.commit_agent_work(mutation).await.unwrap();
                    (
                        scans::snapshot(ScanCaller::CapacitySettlement(operation), true),
                        reads::snapshot(AGENT_LOG),
                    )
                }))
                .await;
                drop(observation);
                assert_eq!(
                    f.attempts.load(Ordering::SeqCst) - before_attempts,
                    if conflict { 2 } else { 1 }
                );
                assert_eq!(scan[0], u64::from(attempt == 0));
                if attempt > 0 {
                    assert_eq!(
                        bounded[2], 2,
                        "tail proof plus exact marker, independent of history/conflicts"
                    );
                    assert!(baseline[2] >= 10_001);
                    assert!(bounded[3] < baseline[3] / 100);
                }
                assert_eq!(
                    f.row().await,
                    expected,
                    "same Agent and integrity at {operation:?}/{effect:?}/{attempt}"
                );
                for (total, value) in total_scans.iter_mut().zip(scan) {
                    *total += value;
                }
                eprintln!("capacity_settlement operation={operation:?} effect={effect:?} conflict={conflict} retry={attempt} full_documents={} bounded_documents={} full_bytes={} bounded_bytes={} scans={}",
                    baseline[2], bounded[2], baseline[3], bounded[3], scan[0]);
            }
            assert_eq!(total_scans[0], 1);
            assert_eq!(total_scans[1], 10_001);
            assert_eq!(
                f.store
                    .agent_log
                    .count_documents(doc! {"agent_id": f.agent.id.as_str()})
                    .await
                    .unwrap(),
                10_001
            );
            decision(&metrics.render(), operation, "audit_due", 1);
            decision(&metrics.render(), operation, "proof", 2);
            if conflict {
                decision(&metrics.render(), operation, "conflict_reuse", 3);
            }
            f.cleanup().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn capacity_settlement_gates_restart_expiry_and_untrusted_proofs_scan() {
    for mode in [
        "off",
        "cohort_off",
        "restart",
        "expiry",
        "missing",
        "stale",
        "unsupported",
        "untrusted",
    ] {
        let mut f = seeded(STOP_CLOSE).await;
        warm(&mut f).await;
        match mode {
            "off" => f.store = f.store.with_bounded_close_retries(false),
            "cohort_off" => f.store.bounded_admission_agents.clear(),
            "restart" => {
                f.store = MongoSandboxStore::open(&f.client, &f.name)
                    .await
                    .unwrap()
                    .with_fleet_log_percentage(100)
                    .with_bounded_close_retries(true)
            }
            "expiry" => f.store.retry_audits.expire(&f.agent),
            "missing" => f.change(doc! {"$unset": {INTEGRITY_FIELD: ""}}).await,
            "stale" => {
                f.change(doc! {"$inc": {"agent_log_integrity_v1.bound_agent_revision": -1_i64}})
                    .await
            }
            "unsupported" => {
                f.change(doc! {"$set": {"agent_log_integrity_v1.format": 99_i64}})
                    .await
            }
            "untrusted" => {
                f.change(
                    doc! {"$set": {"agent_log_integrity_v1.semantic_checkpoint_v1.valid": false}},
                )
                .await
            }
            _ => unreachable!(),
        }
        let mutation = proposal(&f, THIRD, FOURTH).await;
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let metrics = recorder.handle();
        let observation = metrics::set_default_local_recorder(&recorder);
        scans::isolated_test(async {
            f.store.commit_agent_work(mutation.clone()).await.unwrap();
            assert_eq!(
                scans::snapshot(ScanCaller::CapacitySettlement(MajorOpKind::StopAgent), true)[0],
                1,
                "{mode}"
            );
        })
        .await;
        drop(observation);
        assert_eq!(
            f.store.get_agent(&f.agent.id).await.unwrap(),
            Some(mutation.agent)
        );
        let reason = match mode {
            "off" => "flag_disabled",
            "cohort_off" => "cohort_excluded",
            "restart" | "expiry" => "audit_due",
            _ => "proof_fallback",
        };
        decision(&metrics.render(), MajorOpKind::StopAgent, reason, 1);
        f.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn numbered_cleanup_reaches_the_log_limit_through_the_worker() {
    use super::cleanup_fixture::{failure_worker, run_numbered_cleanup};
    use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
    use crate::store::sandbox_mongo_integration_tests::capacity_fixtures::{
        fill_normal_capacity, fingerprint,
    };

    for operation in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let mut f = Fixture::without_retained_failure(100).await;
        let (worker, receiver) = failure_worker(&mut f, operation).await;
        f.agent = fill_normal_capacity(&f.store, f.agent, false).await;
        let before = f.agent.clone();
        let id = &before.id;
        let head = before.conversation.last_seq;
        assert_eq!(head, 10_000);
        let retained = fingerprint(&f.readback, id, head).await;
        *receiver.failure.lock().unwrap() = Some(layer3_adapter::AdapterError::Unavailable(
            "fixture capacity cleanup transport refused".into(),
        ));
        let (result, scan) = scans::isolated_test(async {
            let result = run_numbered_cleanup(&f, &worker).await;
            (
                result,
                scans::snapshot(ScanCaller::CapacitySettlement(operation), true),
            )
        })
        .await;
        assert_eq!(scan[0], 1, "{operation:?}");
        assert_eq!(scan[1], head);
        let saved = f.readback.get_agent(id).await.unwrap().unwrap();
        assert_eq!(saved.status, before.status);
        assert_eq!(fingerprint(&f.readback, id, head).await, retained);
        let count = f
            .store
            .agent_log
            .count_documents(doc! {"agent_id": id.as_str()})
            .await
            .unwrap();
        match result {
            Err(ExecError::Store(SandboxStoreError::AgentLogCapacityExceeded)) => {
                assert_eq!(saved.work, before.work);
                assert_eq!(saved.revision, before.revision);
                assert_eq!(saved.conversation.last_seq, head);
                assert_eq!(count, head);
            }
            Ok(Outcome::RetryScheduled) => {
                assert_eq!(saved.work.attempts, before.work.attempts + 1);
                assert_eq!(saved.revision, before.revision + 1);
                assert_eq!(saved.conversation.last_seq, head + 1);
                assert_eq!(count, head + 1);
                let marker = f
                    .readback
                    .agent_log_entry(id, head + 1)
                    .await
                    .unwrap()
                    .unwrap();
                assert!(matches!(
                    marker.kind,
                    AgentLogKind::LifecycleCapacityExhausted { failure }
                        if failure.class == layer2_core::sandbox::store::AGENT_LOG_CAPACITY_FAILURE
                ));
            }
            result => panic!("unexpected numbered cleanup outcome for {operation:?}: {result:?}"),
        }
        f.cleanup().await;
    }
}
