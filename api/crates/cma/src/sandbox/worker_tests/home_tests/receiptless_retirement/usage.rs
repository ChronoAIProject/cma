use super::*;
use layer2_core::sandbox::store::PageRequest;
use layer2_core::sandbox_usage::{UsageEvent, UsageEventKind};
use layer2_core::sandbox_usage_service::SandboxUsageStore;

async fn usage_events(store: &MongoSandboxStore, id: &SandboxId) -> Vec<UsageEvent> {
    let page = store
        .usage_events(id, &PageRequest::default())
        .await
        .unwrap();
    assert!(page.next.is_none());
    assert!(!page.items.is_empty());
    assert!(page.items.iter().all(|event| {
        event.allocation.disk_gib == 0
            && event.next_allocation.disk_gib == 0
            && event.quantity.disk_gib_seconds == 0
    }));
    page.items
}

pub(super) async fn assert_unreleased(store: &MongoSandboxStore, id: &SandboxId) {
    let state = store.usage(id).await.unwrap().unwrap();
    assert_eq!(state.status, SandboxStatus::Retiring.as_str());
    assert_eq!(state.allocation.disk_gib, 0);
    assert!(!usage_events(store, id)
        .iter()
        .any(|event| event.kind == UsageEventKind::Terminated));
}

pub(super) async fn assert_final_release(
    store: &MongoSandboxStore,
    writer: &OutboxDebtStore,
    target: &RetireTarget<'_>,
) {
    let now = writer.server_time_ms().await.unwrap();
    let retention = Duration::from_secs(60);
    let published = store
        .publish_retirement(target, now, retention)
        .await
        .unwrap();
    assert!(matches!(published, RetirementPublication::Retired { .. }));
    let state = store.usage(target.sandbox_id).await.unwrap().unwrap();
    assert_eq!(state.status, SandboxStatus::Retired.as_str());
    let parent = store.get_sandbox(target.sandbox_id).await.unwrap().unwrap();
    let home = parent.lifecycle.home.unwrap();
    assert!(home.released);
    assert!(home.receipt.is_none());

    let mut events = usage_events(store, target.sandbox_id).await;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == UsageEventKind::Terminated)
            .count(),
        1
    );
    events.sort_by_key(|event| event.revision);
    assert!(events
        .windows(2)
        .all(|pair| pair[0].revision + 1 == pair[1].revision
            && pair[0].ended_at <= pair[1].started_at));
    assert_eq!(
        store
            .publish_retirement(target, now, retention)
            .await
            .unwrap(),
        published
    );
    let mut replay = usage_events(store, target.sandbox_id).await;
    replay.sort_by_key(|event| event.revision);
    assert_eq!(replay, events);
}
