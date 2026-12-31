use super::*;
use crate::agent_ownership::{
    test_support::MemoryOwnershipStore, MaintenancePolicy, Member, DEFAULT_MAX_OWNED_AGENTS,
    PROTOCOL_VERSION,
};
use std::{future::ready, sync::Mutex};
use tokio::sync::Notify;

fn member() -> Member {
    Member {
        instance_id: "runner".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://runner.invalid".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    }
}

#[tokio::test(start_paused = true)]
async fn the_renewal_ends_first_and_every_loop_keeps_its_phase() {
    let start = || async {
        let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
        let policy = MaintenancePolicy::ContainFailures;
        OwnershipCoordinator::register_with_policy(store, member(), false, policy)
            .await
            .unwrap()
    };
    // A failure stops three loops in the same poll. The renewal wins each time.
    for _ in 0..16 {
        let coordinator = start().await;
        let running = tokio::spawn(run_observed(coordinator.clone(), |_| ready(Ok(())), |_| {}));
        tokio::task::yield_now().await;
        coordinator.fail().await;
        assert_eq!(
            running.await.unwrap().unwrap_err().phase,
            "ownership_maintenance"
        );
    }

    let coordinator = start().await;
    let running = tokio::spawn(run_observed(coordinator.clone(), |_| ready(Ok(())), |_| {}));
    tokio::task::yield_now().await;
    coordinator.stop_admission();
    assert!(running.await.unwrap().is_ok());

    let refused = |_| ready(Err(OwnershipError::Unavailable("refused".into())));
    let failure = run_observed(start().await, refused, |_| {})
        .await
        .unwrap_err();
    assert_eq!(failure.phase, "receiver_housekeeping");
    assert_eq!(failure.error, OwnershipError::Unavailable("refused".into()));
}

#[tokio::test(start_paused = true)]
async fn membership_stream_reopens_after_one_second() {
    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let coordinator = OwnershipCoordinator::register(store, member())
        .await
        .unwrap();
    let opens = Arc::new(Mutex::new(Vec::new()));
    let changed = Arc::new(Notify::new());
    let watcher = tokio::spawn(watch_membership_changes(coordinator.clone(), {
        let opens = opens.clone();
        let changed = changed.clone();
        move || {
            opens.lock().unwrap().push(Instant::now());
            changed.notify_one();
            let closed = futures_util::stream::iter([Ok::<_, OwnershipError>(())]);
            std::future::ready(Ok(closed))
        }
    }));
    changed.notified().await;
    let start = opens.lock().unwrap()[0];
    tokio::time::advance(Duration::from_millis(999)).await;
    assert_eq!(opens.lock().unwrap().as_slice(), [start]);
    changed.notified().await;
    assert_eq!(opens.lock().unwrap().as_slice(), [start, start + Duration::from_secs(1)]);
    coordinator.stop_admission();
    watcher.await.unwrap();
    assert_eq!(opens.lock().unwrap().len(), 2);
}
