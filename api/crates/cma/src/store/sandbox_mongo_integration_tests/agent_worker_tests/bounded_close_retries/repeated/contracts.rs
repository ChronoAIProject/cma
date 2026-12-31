use super::*;
use layer2_core::sandbox::store::{plan_agent_repeated_failure, AgentRepeatedFailure};

pub(super) fn proposal(
    agent: &Agent,
    marker: &AgentLogEntry,
    at: &str,
    due: &str,
) -> AgentRepeatedFailure {
    plan_agent_repeated_failure(
        agent,
        Some(marker),
        "runtime_unavailable",
        "worker",
        agent.operation_lease().unwrap().op_fence,
        at,
        due,
    )
    .unwrap()
    .unwrap()
}

pub(super) async fn seeded() -> Fixture {
    seeded_effect(STOP_CLOSE).await
}

async fn seeded_effect(
    (operation, effect, historical_label): (MajorOpKind, AgentEffect, &str),
) -> Fixture {
    let mut f = Fixture::new(1_000).await;
    position(&mut f, operation, effect).await;
    f.store = f.store.with_bounded_close_retries(false);
    if operation != MajorOpKind::StopAgent {
        f.store
            .append_agent_log(
                &f.agent.id,
                MINUTE.into(),
                fixture::retained_failure(historical_label, "runtime_unavailable"),
            )
            .await
            .unwrap();
        f.agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    }
    let first = repeated_retry(&f.store, retry(&f.agent)).await;
    f.store
        .commit_agent_work_repeated_failure(first, None)
        .await
        .unwrap();
    f.agent = claim(&f.store, &f.agent.id, TWO_MINUTES).await;
    f.store = f.store.with_bounded_close_retries(true);
    f
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn repeated_failure_bounds_scans_with_conflicts_and_matches_full_snapshot() {
    for (operation, effect, historical_label) in CLEANUP_CASES {
        for conflict in [false, true] {
            let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let metrics = recorder.handle();
            let baseline_recorder =
                metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
            let baseline_metrics = baseline_recorder.handle();
            let mut f = seeded_effect((operation, effect, historical_label)).await;
            let initial_head = f.agent.conversation.last_seq;
            let caller = ScanCaller::WorkerPublication(operation);
            let marker = f
                .store
                .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
                .await
                .unwrap()
                .unwrap();
            let mut totals = [0; 4];
            let mut checkouts = 0;
            let mut commands = 0;
            let mut attempts = 0;
            let mut elapsed = 0;
            let mut latencies = Vec::new();
            let admin =
                Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
                    .await
                    .unwrap();
            for attempt in 0..4 {
                let seconds = seconds_from_rfc3339(TWO_MINUTES).unwrap() + attempt * 60;
                let at = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
                let due = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds + 60));
                if attempt > 0 {
                    f.agent = claim(&f.store, &f.agent.id, &at).await;
                }
                let retry = proposal(&f.agent, &marker, &at, &due);
                // Compare every persisted Agent and integrity field, including
                // bounded repeats after the first complete audit. Keep reference
                // publications outside the measured interval and audit cache.
                let original = f.row().await;
                f.store = f.store.with_bounded_close_retries(false);
                let observation = metrics::set_default_local_recorder(&baseline_recorder);
                f.store
                    .commit_agent_work_repeated_failure(retry.clone(), None)
                    .await
                    .unwrap();
                drop(observation);
                let expected = f.row().await;
                f.reset(original).await;
                f.store = f.store.with_bounded_close_retries(true);
                if conflict {
                    admin.database("admin").run_command(doc! { "configureFailPoint": "failCommand", "mode": { "times": 1 },
                    "data": { "failCommands": ["update"], "appName": &f.app, "errorCode": 112, "errorLabels": ["TransientTransactionError"] }
                }).await.unwrap();
                }
                let start_checkouts = f.checkouts.load(Ordering::SeqCst);
                let start_commands = f.commands.load(Ordering::SeqCst);
                let start_attempts = f.attempts.load(Ordering::SeqCst);
                let start = Instant::now();
                let observation = metrics::set_default_local_recorder(&recorder);
                let scan = scans::isolated_test(async {
                    f.store
                        .commit_agent_work_repeated_failure(retry.clone(), None)
                        .await
                        .unwrap();
                    scans::snapshot(caller, true)
                })
                .await;
                drop(observation);
                let micros = start.elapsed().as_micros();
                elapsed += micros;
                latencies.push(micros);
                commands += f.commands.load(Ordering::SeqCst) - start_commands;
                attempts += f.attempts.load(Ordering::SeqCst) - start_attempts;
                checkouts += f.checkouts.load(Ordering::SeqCst) - start_checkouts;
                assert_eq!(scan[0], u64::from(attempt == 0));
                for (total, value) in totals.iter_mut().zip(scan) {
                    *total += value;
                }
                assert_eq!(
                    f.store.get_agent(&f.agent.id).await.unwrap(),
                    Some(retry.mutation.agent)
                );
                assert_eq!(f.row().await, expected);
            }
            let saved = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
            assert_eq!(saved.conversation.last_seq, initial_head);
            assert_eq!(saved.work.attempts, 5);
            assert_eq!(
                f.store
                    .agent_log
                    .count_documents(doc! {"agent_id": f.agent.id.as_str()})
                    .await
                    .unwrap(),
                initial_head
            );
            assert_eq!(attempts, if conflict { 8 } else { 4 });
            let rendered = metrics.render();
            let baseline_rendered = baseline_metrics.render();
            for (text, mode, expected) in
                [(&baseline_rendered, "off", 4), (&rendered, "on", attempts)]
            {
                let counter = text.lines().find(|line| {
                    line.starts_with("cma_agent_close_retry_eligible_attempts_total{")
                        && line.contains(&format!("mode=\"{mode}\""))
                        && line.contains("cohort=\"included\"")
                });
                if operation == MajorOpKind::StopAgent {
                    let line = counter.expect("eligible CloseProcess attempts must be exported");
                    assert!(line.ends_with(&format!(" {expected}")), "{line}");
                } else {
                    assert!(
                        counter.is_none(),
                        "unrelated effect {operation:?}/{effect:?}"
                    );
                }
            }
            for (outcome, expected) in [
                ("completed_full", 1),
                ("skipped_proof", 3),
                ("skipped_conflict_reuse", if conflict { 4 } else { 0 }),
            ] {
                let line = rendered.lines().find(|line| {
                    line.starts_with("cma_agent_retry_audits_total{")
                        && line.contains(&format!("outcome=\"{outcome}\""))
                });
                if expected == 0 {
                    assert!(line.is_none());
                } else {
                    let line = line.expect("retry verification counter must be exported");
                    assert!(line.contains(&format!("worker_step=\"{}\"", caller.worker_step())));
                    assert!(line.ends_with(&format!(" {expected}")), "{line}");
                }
            }
            latencies.sort_unstable();
            let p50_us = latencies[1];
            let p95_us = latencies[3];
            eprintln!("retry_single_marker operation={operation:?} effect={effect:?} conflict={conflict} repeated_publications=4 commands={commands} attempts={attempts} inferred_attempts={} scans={} documents={} bytes={} checkouts={checkouts} elapsed_us={elapsed} p50_us={p50_us} p95_us={p95_us} added_lines=0", if conflict {8} else {4}, totals[0], totals[1], totals[2]);
            f.cleanup().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_restart_expiry_rollback_and_class_change() {
    let mut f = seeded().await;
    let marker = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    for attempt in 0..5 {
        let seconds = seconds_from_rfc3339(TWO_MINUTES).unwrap() + attempt * 60;
        let at = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
        let due = rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds + 60));
        if attempt > 0 {
            f.agent = claim(&f.store, &f.agent.id, &at).await;
        }
        if attempt == 2 {
            crate::store::agent_worker_transaction::retry_audit::expire(
                &f.store.retry_audits,
                &f.agent,
            );
        } else if attempt == 3 {
            f.store = MongoSandboxStore::open(&f.client, &f.name)
                .await
                .unwrap()
                .with_fleet_log_percentage(100)
                .with_bounded_close_retries(true);
        } else if attempt == 4 {
            f.store = f.store.with_bounded_close_retries(false);
        }
        scans::isolated_test(async {
            f.store
                .commit_agent_work_repeated_failure(proposal(&f.agent, &marker, &at, &due), None)
                .await
                .unwrap();
            assert_eq!(scans::snapshot(CALLER, true)[0], u64::from(attempt != 1));
        })
        .await;
    }
    let at = "2026-09-05T00:07:00Z";
    f.agent = claim(&f.store, &f.agent.id, at).await;
    // A full-audit writer can resume the metadata-only retry after a restart.
    let old = proposal(&f.agent, &marker, at, "2026-09-05T00:08:00Z");
    f.store
        .commit_agent_work_repeated_failure(old, None)
        .await
        .unwrap();
    f.agent = claim(&f.store, &f.agent.id, "2026-09-05T00:08:00Z").await;
    let tail = f
        .store
        .agent_log_entry(&f.agent.id, f.agent.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    assert!(plan_agent_repeated_failure(
        &f.agent,
        Some(&tail),
        "different_class",
        "worker",
        f.agent.operation_lease().unwrap().op_fence,
        "2026-09-05T00:08:00Z",
        "2026-09-05T00:09:00Z"
    )
    .unwrap()
    .is_none());
    let tail = f
        .store
        .append_agent_log(
            &f.agent.id,
            "2026-09-05T00:08:00Z".into(),
            fixture::retained_failure("close_process", "different_class"),
        )
        .await
        .unwrap();
    f.agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    let reenabled = plan_agent_repeated_failure(
        &f.agent,
        Some(&tail),
        "different_class",
        "worker",
        f.agent.operation_lease().unwrap().op_fence,
        "2026-09-05T00:08:00Z",
        "2026-09-05T00:09:30Z",
    )
    .unwrap()
    .unwrap();
    f.store = f.store.with_bounded_close_retries(true);
    f.store
        .commit_agent_work_repeated_failure(reenabled, None)
        .await
        .unwrap();
    assert_eq!(
        f.store
            .agent_log
            .count_documents(doc! { "agent_id": f.agent.id.as_str() })
            .await
            .unwrap(),
        1_003
    );
    f.cleanup().await;
}
