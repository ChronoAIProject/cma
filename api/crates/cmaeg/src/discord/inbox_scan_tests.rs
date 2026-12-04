use super::InboxStore;
use crate::discord::{dispatch_fixture::Setup, journal_fixture::Row};

#[tokio::test]
async fn inbox_scan_skips_replica_and_non_v1_heads_before_get() {
    let f = Setup::new(true).await;
    let inbox_id = f.message(|_| {}).await;
    let v2_id = uuid::Uuid::new_v4().to_string();
    let v3_id = uuid::Uuid::new_v4().to_string();
    let replica_v1_id = uuid::Uuid::new_v4().to_string();
    let expiry = Some(f.now() + 86_400);
    {
        let mut rows = f.fixture.memory.rows.lock().unwrap();
        for (id, version) in [
            (v2_id.clone(), 2),
            (v3_id.clone(), 3),
            (replica_v1_id.clone(), 1),
        ] {
            rows.insert(
                id,
                Row {
                    blob: vec![9, 9, 9],
                    version,
                    owner: f.channel.owner.subject.clone(),
                    expiry,
                },
            );
        }
    }
    let store = InboxStore::new(
        f.fixture
            .store
            .channels
            .clone()
            .with_replica_discovery_ids([replica_v1_id.clone()]),
        f.fixture.store.keys.clone(),
    );
    f.fixture.memory.record_reads.lock().unwrap().clear();

    let page = store.page(None, f.now()).await.unwrap();
    assert_eq!(page.invalid, 0);
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].id, inbox_id);
    assert!(page.next_cursor.is_none());

    let reads = f.fixture.memory.record_reads.lock().unwrap().clone();
    assert_eq!(reads.get(&inbox_id).copied(), Some(1));
    assert_eq!(reads.get(&v2_id).copied().unwrap_or(0), 0);
    assert_eq!(reads.get(&v3_id).copied().unwrap_or(0), 0);
    assert_eq!(reads.get(&replica_v1_id).copied().unwrap_or(0), 0);
}

#[tokio::test]
async fn inbox_scan_preserves_raw_pagination_cursor_when_all_heads_skipped() {
    let f = Setup::new(true).await;
    f.fixture.memory.rows.lock().unwrap().clear();
    let expiry = Some(f.now() + 86_400);
    let mut ids = Vec::with_capacity(34);
    let mut replica_ids = Vec::new();
    for idx in 1..=34_u16 {
        let id = format!("00000000-0000-4000-8000-{idx:012x}");
        let is_replica = idx % 2 == 0;
        if is_replica {
            replica_ids.push(id.clone());
        }
        f.fixture.memory.rows.lock().unwrap().insert(
            id.clone(),
            Row {
                blob: vec![9],
                version: if is_replica { 1 } else { 2 },
                owner: f.channel.owner.subject.clone(),
                expiry,
            },
        );
        ids.push(id);
    }
    let store = InboxStore::new(
        f.fixture
            .store
            .channels
            .clone()
            .with_replica_discovery_ids(replica_ids),
        f.fixture.store.keys.clone(),
    );
    f.fixture.memory.record_reads.lock().unwrap().clear();

    let first = store.page(None, f.now()).await.unwrap();
    assert!(first.entries.is_empty());
    assert_eq!(first.invalid, 0);
    assert_eq!(first.next_cursor.as_deref(), Some(ids[31].as_str()));
    assert!(f.fixture.memory.record_reads.lock().unwrap().is_empty());

    let second = store
        .page(first.next_cursor.as_deref(), f.now())
        .await
        .unwrap();
    assert!(second.entries.is_empty());
    assert_eq!(second.invalid, 0);
    assert!(second.next_cursor.is_none());
    assert!(f.fixture.memory.record_reads.lock().unwrap().is_empty());
}
