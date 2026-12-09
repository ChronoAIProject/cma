use super::*;
use crate::{
    activity::{history, ObservedActivity},
    ingress::{routing_plan::fixture, routing_store::test_server::Server},
    turns::observer::{ActivityObserver, NoopObserver},
};
use std::sync::atomic::Ordering;
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

const OWNER: &str = "owner";
const RECORD: &str = "record";

fn midnight() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp((today() - 1) * 86_400).unwrap()
}

fn captured_history(
    keys: Arc<MasterKeyRing>,
) -> (
    Arc<history::test_repository::Memory>,
    Arc<history::ActivityHistory>,
) {
    let memory = Arc::new(history::test_repository::Memory::default());
    let history = Arc::new(history::ActivityHistory::new(
        Some(memory.clone()),
        keys,
        history::Config {
            enabled: true,
            capture: true,
            ..Default::default()
        },
    ));
    (memory, history)
}

fn receipt(received: OffsetDateTime, original: OffsetDateTime) -> ChannelActivity {
    let message = fixture::message("synthetic");
    let mut row = ChannelActivity::metadata(
        message.event_id.to_string(),
        message.source,
        message.actor,
        message.conversation,
        original.format(&Rfc3339).unwrap(),
        received.format(&Rfc3339).unwrap(),
    );
    row.source_refusal = Some("attachment_unsupported".into());
    row
}

#[tokio::test]
async fn refusal_replicas_share_one_receipt_across_utc_midnight() {
    let before = midnight() - Duration::seconds(1);
    let after = midnight() + Duration::seconds(1);
    assert_concurrent_receipts(before, after, false).await;
    assert_concurrent_receipts(before, after, true).await;
}

#[tokio::test]
async fn same_day_refusal_replicas_share_one_receipt() {
    let before = midnight() - Duration::seconds(2);
    assert_concurrent_receipts(before, before + Duration::seconds(1), false).await;
}

async fn assert_concurrent_receipts(before: OffsetDateTime, after: OffsetDateTime, capture: bool) {
    let server = Server::start_realtime().await;
    let keys = Arc::new(fixture::keys());
    let (_, history) = captured_history(keys.clone());
    let new_store = || {
        let store = ActivityStore::new(server.records.clone(), keys.clone());
        Arc::new(if capture {
            store.with_history(history.clone())
        } else {
            store
        })
    };
    let first = ObservedActivity::new(new_store(), Arc::new(NoopObserver));
    let second = ObservedActivity::new(new_store(), Arc::new(NoopObserver));
    let record = RecordId::new(RECORD).unwrap();

    server.synchronize_next_two_writes();
    let (a, b) = tokio::join!(
        first.source_refused(OWNER, &record, receipt(before, before), before),
        second.source_refused(OWNER, &record, receipt(after, before), after),
    );
    assert_eq!((a, b), (Ok(()), Ok(())));
    let page = new_store().latest(OWNER, RECORD).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let stable_id = identifier(OWNER, RECORD, before.unix_timestamp().div_euclid(86_400));
    assert_eq!(
        server
            .memory
            .rows
            .lock()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        [&stable_id]
    );
    let saved_at = page.items[0].received_at.clone();
    if capture {
        assert_history_matches(&history, &page.items[0]).await;
    }
    drop((first, second));
    let retry = ObservedActivity::new(new_store(), Arc::new(NoopObserver));
    let next_day = midnight() + Duration::seconds(2);
    retry
        .source_refused(OWNER, &record, receipt(next_day, before), next_day)
        .await
        .unwrap();
    let page = new_store().latest(OWNER, RECORD).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].received_at, saved_at);
    assert!(page.items[0].consumers.is_empty());
}

#[tokio::test]
async fn refusal_confirms_a_committed_write_with_a_lost_response() {
    let server = Server::start_realtime().await;
    let store = ActivityStore::new(server.records.clone(), Arc::new(fixture::keys()));
    let before = midnight() - Duration::seconds(1);
    let row = receipt(before, before);
    server.fault(identifier(OWNER, RECORD, today() - 2), true, false);
    store.persist_refusal(OWNER, RECORD, &row).await.unwrap();
    assert_eq!(
        store.latest(OWNER, RECORD).await.unwrap().items[0].received_at,
        row.received_at
    );
}

#[tokio::test]
async fn refusal_retry_repairs_history_after_recent_activity_commits() {
    let server = Server::start_realtime().await;
    let keys = Arc::new(fixture::keys());
    let (memory, history) = captured_history(keys.clone());
    let new_store =
        || ActivityStore::new(server.records.clone(), keys.clone()).with_history(history.clone());
    let before = midnight() - Duration::seconds(1);
    let first = receipt(before, before);
    memory.fail_insert.store(true, Ordering::SeqCst);
    assert!(new_store()
        .persist_refusal(OWNER, RECORD, &first)
        .await
        .is_err());
    memory.fail_insert.store(false, Ordering::SeqCst);
    let store = new_store();
    let retry = receipt(midnight(), before);
    store.persist_refusal(OWNER, RECORD, &retry).await.unwrap();
    let page = store.latest(OWNER, RECORD).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].received_at, first.received_at);
    assert_history_matches(&history, &first).await;
}

#[tokio::test]
async fn upgraded_refusal_replay_recovers_the_first_receipt_from_history() {
    for reason in ["attachment_unsupported", "target_unknown"] {
        let server = Server::start_realtime().await;
        let keys = Arc::new(fixture::keys());
        let (memory, history) = captured_history(keys.clone());
        let new_store = || {
            ActivityStore::new(server.records.clone(), keys.clone()).with_history(history.clone())
        };
        let before = midnight() - Duration::seconds(1);
        let after = before + Duration::seconds(2);
        let first_received = before + Duration::milliseconds(123);
        let mut first = receipt(first_received, before);
        let mut retry = receipt(after, before);
        first.source_refusal = Some(reason.into());
        retry.source_refusal = Some(reason.into());

        // The previous writer could commit history and fail before publishing recent Activity.
        let old = new_store();
        server.fault(identifier(OWNER, RECORD, today() - 2), false, false);
        assert!(old
            .persist_receipt(OWNER, RECORD, first.clone(), first_received)
            .await
            .is_err());
        assert!(old.latest(OWNER, RECORD).await.unwrap().items.is_empty());
        old.persist_receipt(OWNER, RECORD, retry.clone(), after)
            .await
            .unwrap();
        let page = old.latest(OWNER, RECORD).await.unwrap();
        assert_eq!(page.items[0].received_at, retry.received_at);
        assert_history_matches(&history, &first).await;

        let day = after.unix_timestamp().div_euclid(86_400);
        let id = identifier(OWNER, RECORD, day);
        let mut neighbor = receipt(after, after);
        neighbor.event_id = "unrelated".into();
        neighbor.source_refusal = None;
        Change::state("consumer", ConsumerState::Completed, None).apply(&mut neighbor);
        old.modify(OWNER, RECORD, day, |bucket| {
            let mut neighbor = neighbor.clone();
            neighbor.consumers[0].display_name = Some(String::new());
            bucket.items.push(neighbor);
            // Make the legacy bucket full. Restoring the fractional timestamp
            // must retain every row even when the repair increases its size.
            let spare = MAX_PLAINTEXT - serde_json::to_vec(bucket).unwrap().len();
            bucket.items.last_mut().unwrap().consumers[0].display_name = Some("x".repeat(spare));
        })
        .await
        .unwrap();
        let original_expiry = server.memory.rows.lock().unwrap()[&id].expiry;
        let original_history = memory
            .events
            .lock()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone();
        drop(old);

        server.fault(id.clone(), true, false);
        let upgraded = new_store();
        upgraded
            .persist_refusal(OWNER, RECORD, &retry)
            .await
            .unwrap();
        let writes = server.memory.writes.load(Ordering::SeqCst);
        new_store()
            .persist_refusal(OWNER, RECORD, &retry)
            .await
            .unwrap();
        assert_eq!(server.memory.writes.load(Ordering::SeqCst), writes);
        let page = new_store().latest(OWNER, RECORD).await.unwrap();
        assert_eq!(page.items.len(), 2);
        let recent = page
            .items
            .iter()
            .find(|item| item.event_id == first.event_id)
            .unwrap();
        assert_eq!(recent.received_at, first.received_at);
        assert_eq!(recent.source_refusal, first.source_refusal);
        assert!(recent.consumers.is_empty());
        assert_history_matches(&history, recent).await;
        assert_eq!(
            page.items
                .iter()
                .find(|item| item.event_id == neighbor.event_id)
                .unwrap()
                .consumers[0]
                .state,
            ConsumerState::Completed
        );
        let rows = server.memory.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[&id].expiry, original_expiry);
        let stored = memory.events.lock().unwrap();
        let current_history = stored.values().next().unwrap();
        assert_eq!(current_history.blob, original_history.blob);
        assert_eq!(current_history.expires_ms, original_history.expires_ms);
        assert_eq!(current_history.sequence, original_history.sequence);
    }
}

#[tokio::test]
async fn retained_refusal_keeps_its_legacy_placement() {
    let server = Server::start_realtime().await;
    let keys = Arc::new(fixture::keys());
    let (_, history) = captured_history(keys.clone());
    let store = ActivityStore::new(server.records.clone(), keys).with_history(history.clone());
    let original = midnight() - Duration::seconds(1);
    let first = receipt(midnight(), original);
    let later = receipt(midnight() + Duration::days(1), original);
    let legacy_day = today() - 1;
    store
        .modify(OWNER, RECORD, legacy_day, |bucket| {
            bucket.items.push(first.clone())
        })
        .await
        .unwrap();
    store
        .modify(OWNER, RECORD, legacy_day + 1, |bucket| {
            bucket.items.push(later.clone())
        })
        .await
        .unwrap();
    store.persist_refusal(OWNER, RECORD, &later).await.unwrap();
    let page = store.latest(OWNER, RECORD).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].received_at, first.received_at);
    assert_history_matches(&history, &first).await;
    assert_eq!(server.memory.rows.lock().unwrap().len(), 2);
    assert_eq!(server.memory.writes.load(Ordering::SeqCst), 3);
    for day in [legacy_day, legacy_day + 1] {
        let (bucket, _) = store.read(OWNER, RECORD, day).await.unwrap().unwrap();
        assert_eq!(bucket.items[0].received_at, first.received_at);
        let id = identifier(OWNER, RECORD, day);
        assert_eq!(
            server.memory.rows.lock().unwrap()[&id].expiry,
            (day + RETENTION_DAYS) * 86_400
        );
    }
}

async fn assert_history_matches(history: &history::ActivityHistory, row: &ChannelActivity) {
    let at = OffsetDateTime::parse(&row.received_at, &Rfc3339).unwrap();
    let page = history
        .page(
            OWNER,
            RECORD,
            history::HistoryQuery {
                from: Some((at - Duration::days(1)).format(&Rfc3339).unwrap()),
                until: Some((at + Duration::hours(1)).format(&Rfc3339).unwrap()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].activity.event_id, row.event_id);
    assert_eq!(page.items[0].activity.received_at, row.received_at);
    assert_eq!(page.items[0].activity.source_refusal, row.source_refusal);
}
