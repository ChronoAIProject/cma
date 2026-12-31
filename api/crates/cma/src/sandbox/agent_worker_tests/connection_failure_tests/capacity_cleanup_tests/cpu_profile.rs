//! Manual measurement of the real claim/failure transaction, without provider I/O.
use super::direct_retry_tests::{make_retry_due, Fixture};
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::admit_delete;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::lifecycle::MajorOpKind;

#[tokio::test]
#[ignore = "manual CPU profile; requires an owned disposable replica set"]
async fn cleanup_retry_profile() {
    let count = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture::with_checkouts(Some(count.clone())).await;
    let scope = &fixture.scope;
    let agent = admit_delete(scope, "cleanup-cpu").await;
    let store = &scope.harness.store;

    for large in [false, true] {
        if large {
            fill_history(&fixture.client, &fixture.name, &scope.harness, &agent.id).await;
        }
        let before = count.load(Ordering::SeqCst);
        let cpu = cpu_seconds();
        let started = std::time::Instant::now();
        for _ in 0..30 {
            let claim = fixture.claim(&agent.id).await;
            assert_eq!(claim.lease.op_kind, MajorOpKind::DeleteAgent);
            assert_eq!(
                fixture.retry(store, &claim).await.unwrap(),
                TransitionOutcome::Applied
            );
            let current = scope.harness.stored(&agent.id).await;
            assert_eq!(current.status, AgentStatus::Deleting);
            make_retry_due(scope, &agent.id).await;
        }
        let elapsed = started.elapsed().as_secs_f64();
        let consumed = cpu_seconds() - cpu;
        let checkouts = count.load(Ordering::SeqCst) - before;
        println!(
            "CPU_PROFILE {}",
            serde_json::json!({"phase": if large {"cleanup_retry_10000_entries"} else {"cleanup_retry_short_history"},
            "iterations":30,"wall_seconds":elapsed,"cpu_seconds":consumed,"mean_cores":consumed/elapsed,
            "checkouts":checkouts,"checkouts_per_iteration":checkouts as f64/30.,
            "cpu_ms_per_iteration":consumed*1000./30.,"wall_ms_per_iteration":elapsed*1000./30.})
        );
    }
    // Sample discovery once per logical second. Anchor each logical interval
    // to the database time of its last retry, which uses the server clock.
    let routing = DispatchRouting::fixture();
    let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let work_scope = placement.work_scope().unwrap();
    let mut base = SystemTime::now();
    let mut interval_started = 0;
    let before = count.load(Ordering::SeqCst);
    let cpu = cpu_seconds();
    let started = std::time::Instant::now();
    let mut attempts = 0;
    for second in 0..3600 {
        let at = base + Duration::from_secs(second - interval_started);
        let due = store
            .due_scoped_agent_controls(&work_scope, at, 50, &Default::default())
            .await
            .unwrap();
        if due.iter().any(|candidate| candidate.id == agent.id) {
            make_retry_due(scope, &agent.id).await;
            let claim = fixture.claim(&agent.id).await;
            assert_eq!(
                fixture.retry(store, &claim).await.unwrap(),
                TransitionOutcome::Applied
            );
            let saved = scope.harness.stored(&agent.id).await;
            base = SystemTime::UNIX_EPOCH
                + Duration::from_secs(
                    layer2_core::seconds_from_rfc3339(&saved.updated_at).unwrap(),
                );
            interval_started = second;
            attempts += 1;
        }
    }
    let consumed = cpu_seconds() - cpu;
    let checkouts = count.load(Ordering::SeqCst) - before;
    println!(
        "CPU_PROFILE {}",
        serde_json::json!({"phase":"steady_removal_logical_hour_10000_entries",
        "logical_seconds":3600,"attempts":attempts,"cpu_seconds":consumed,"wall_seconds":started.elapsed().as_secs_f64(),
        "checkouts":checkouts,"checkouts_per_logical_second":checkouts as f64/3600.,"cpu_cores_per_logical_second":consumed/3600.})
    );
    fixture.cleanup().await;
}

fn cpu_seconds() -> f64 {
    let result = std::process::Command::new("ps")
        .args(["-o", "time=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .trim()
        .split(':')
        .fold(0., |sum, part| sum * 60. + part.parse::<f64>().unwrap())
}
