use super::*;
use crate::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, PROTOCOL_VERSION, DEFAULT_MAX_OWNED_AGENTS,
};
use std::sync::Mutex;
use tokio::sync::Notify;

#[tokio::test(start_paused = true)]
async fn membership_stream_reopens_after_one_second() {
    let store = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
    let coordinator = OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "runner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://runner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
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
