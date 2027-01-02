use super::*;
use super::super::{event_document, state_document};
use crate::store::agent_log_segments::mongo_tests::fixtures;
use layer2_core::sandbox_usage::{Allocation, UsageEventKind, UsageTotals};
use mongodb::bson::{doc, RawDocumentBuf};

fn state(id: &str, owner: &SubjectId) -> SandboxUsage {
    SandboxUsage {
        sandbox_id: SandboxId(id.into()),
        owner: owner.clone(),
        name: id.into(),
        status: "active".into(),
        allocation: Allocation {
            running: true,
            cpu_millis: 1000,
            memory_mib: 1024,
            disk_gib: 1,
        },
        created_at: 10,
        tracking_started_at: 10,
        last_observed_at: 10,
        source_seq: 1,
        source_revision: 1,
        revision: 1,
        has_started: true,
        complete_lifecycle: true,
        totals: UsageTotals::default(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn usage_summary_refuses_unsupported_rows_in_its_owner_scope() {
    let (client, name) = fixtures::database("usage_totals").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let owner = SubjectId("affected-owner".into());
    let unrelated = SubjectId("other-owner".into());
    let healthy = state("other-sandbox", &unrelated);
    let mut future = state_document(&state("future-sandbox", &owner)).unwrap();
    future.insert("document_schema_version", 2_i64);
    store
        .sandbox_usage
        .insert_many([
            state_document(&state("current-sandbox", &owner)).unwrap(),
            state_document(&healthy).unwrap(),
            future,
        ])
        .await
        .unwrap();
    let raw = store.sandbox_usage.clone_with_type::<RawDocumentBuf>();
    let before = raw
        .find_one(doc! { "_id": "future-sandbox" })
        .await
        .unwrap()
        .unwrap();

    let as_of = 30;
    for owner in [Some(&owner), None] {
        assert!(matches!(
            store.usage_summary(owner, as_of).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    let summary = store.usage_summary(Some(&unrelated), as_of).await.unwrap();
    assert_eq!(summary.sandbox_count, 1);
    assert_eq!(summary.running_count, 1);
    assert_eq!(
        summary.tracking_started_at,
        Some(healthy.tracking_started_at)
    );
    assert_eq!(summary.totals, healthy.totals_at(as_of).unwrap());
    let after = raw
        .find_one(doc! { "_id": "future-sandbox" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.as_bytes(), after.as_bytes());

    store.sandbox_usage.update_one(
        doc! { "_id": "future-sandbox" },
        doc! { "$set": { "document_schema_version": [1_i64], "record.last_observed_at": "unsupported-shape" } },
    ).await.unwrap();
    assert!(matches!(
        store.usage_summary(Some(&owner), as_of).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

#[test]
fn usage_reader_preserves_legacy_errors() {
    let driver = mongodb::error::Error::custom("usage fixture driver");
    let expected = driver.to_string();
    assert!(matches!(read_error(UsageReadError::Driver(driver)),
        SandboxStoreError::Unavailable(message) if message == expected));
    assert!(matches!(read_error(UsageReadError::Decode(SandboxStoreError::InvalidPage)),
        SandboxStoreError::InvalidPage));
    assert!(matches!(read_error(UsageReadError::InvalidPage), SandboxStoreError::InvalidPage));
    assert!(matches!(read_error(UsageReadError::Corrupt("fixture BSON".into())),
        SandboxStoreError::Corrupt(message) if message == "fixture BSON"));
    assert!(matches!(read_error(UsageReadError::Unavailable("fixture snapshot changed")),
        SandboxStoreError::Unavailable(message) if message == "fixture snapshot changed"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn usage_snapshot_refuses_a_missing_live_lookahead_row() {
    let (client, name) = fixtures::database("usage_snapshot_custody").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let owner = SubjectId("fixture-owner".into());
    let first = state("sandbox-a", &owner);
    let second = state("sandbox-b", &owner);
    let unrelated = state("before-first-sandbox", &SubjectId("other-owner".into()));
    store.sandbox_usage.insert_many([
        state_document(&first).unwrap(), state_document(&second).unwrap(), state_document(&unrelated).unwrap(),
    ]).await.unwrap();
    let event = |revision| UsageEvent {
        sandbox_id: first.sandbox_id.clone(), owner: owner.clone(), revision,
        source_seq: revision, kind: UsageEventKind::Checkpoint,
        started_at: 9 + revision, ended_at: 10 + revision,
        allocation: first.allocation.clone(), next_allocation: first.allocation.clone(),
        status: first.status.clone(), quantity: first.allocation.usage(1).unwrap(),
    };
    let first_event = event(1);
    let second_event = event(2);
    store.sandbox_usage_events.insert_many([
        event_document(&first_event).unwrap(), event_document(&second_event).unwrap(),
    ]).await.unwrap();

    let page = PageRequest { limit: 1, cursor: None };
    assert_eq!(store.usage(&first.sandbox_id).await.unwrap(), Some(first.clone()));
    let live = store.usage_page(Some(&owner), &page).await.unwrap();
    assert_eq!(live.items, [first.clone()]);
    assert_eq!(live.next.as_deref(), Some("sandbox-a"));
    let (snapshots, state_time) = store.usage_snapshot_page(Some(&owner), &page, None).await.unwrap();
    assert_eq!(snapshots, live);

    let rest = store.usage_events(&first.sandbox_id, &PageRequest { limit: 1, cursor: Some("+001".into()) }).await.unwrap();
    assert_eq!(rest.items, [second_event.clone()]);
    assert_eq!(rest.next, None);
    let (events, history_time) = store.usage_snapshot_events(&first.sandbox_id, &page, None).await.unwrap();
    assert_eq!(events.items, [first_event]);
    assert_eq!(events.next.as_deref(), Some("1"));

    store.sandbox_usage.delete_one(mongodb::bson::doc! { "_id": second.sandbox_id.as_str() }).await.unwrap();
    store.sandbox_usage_events.delete_one(mongodb::bson::doc! { "_id": second_event.transaction_id() }).await.unwrap();
    assert!(matches!(store.usage_snapshot_page(Some(&owner), &page, Some(state_time)).await,
        Err(SandboxStoreError::InvalidPage)));
    assert!(matches!(store.usage_snapshot_events(&first.sandbox_id, &page, Some(history_time)).await,
        Err(SandboxStoreError::InvalidPage)));
    client.database(&name).drop().await.unwrap();
}
