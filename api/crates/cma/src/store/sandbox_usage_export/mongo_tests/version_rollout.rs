use super::*;
use crate::store::{
    billing_authority::{format_v1, usage_writer},
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    settings::SETTINGS,
};
use futures_util::TryStreamExt;
use serde_json::Value;

async fn events(fixture: &Fixture, sandbox: &str) -> Vec<FrozenUsageEvent> {
    let rows: Vec<Document> = fixture
        .db
        .collection(OUTBOX)
        .find(doc! {"sandbox_id":sandbox})
        .sort(doc! {"sequence":1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    rows.iter()
        .map(|row| FrozenUsageEvent::read(row).unwrap())
        .collect()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn allocated_writer_preserves_v1_bytes_and_continues_the_chain_with_v2() {
    let fixture = Fixture::new(true).await;
    let parent = fixture.parent("mixed-version-owner").await;
    let capture = fixture.capture();
    let created = source_id(&parent, 1);
    assert!(capture.project_one(&created, now()).await.unwrap());
    let before = events(&fixture, parent.id.as_str()).await;
    assert_eq!(before.len(), 2);
    let original = capture
        .collection(CAPTURES)
        .find_one(doc! {"_id":&created})
        .await
        .unwrap()
        .unwrap();
    let source = super::super::project::read_capture(&original).unwrap();
    let digest = records::hash(&serde_json::to_vec(&source).unwrap());
    assert_eq!(original.get_str("source_digest").unwrap(), digest);

    fixture
        .db
        .collection::<Document>(SETTINGS)
        .insert_many(
            format_v1::proposed_documents()
                .into_iter()
                .chain([usage_writer::preparation()]),
        )
        .await
        .unwrap();
    let prepare_reader = CaptureStore::open(&fixture.client, fixture.db.name(), config())
        .await
        .unwrap();
    assert_eq!(prepare_reader.allocated_destination(), None);
    let mut session = fixture.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    usage_writer::promote(&fixture.db, &mut session, &"a".repeat(64), &"b".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let mut enabled = config();
    enabled.completeness_enabled = true;
    let store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    let promoted_reader = store.usage_capture.clone().unwrap();
    assert!(promoted_reader.allocated_destination().is_some());
    store
        .checkpoint_usage_one(parent.id.as_str(), MINUTE)
        .await
        .unwrap();
    let checkpoint = source_id(&parent, 2);
    assert!(promoted_reader
        .project_one(&checkpoint, now())
        .await
        .unwrap());
    assert!(!promoted_reader
        .project_one(&created, now() + 1)
        .await
        .unwrap());
    let after = events(&fixture, parent.id.as_str()).await;
    assert_eq!(after.len(), before.len() + 1);
    for (old, retained) in before.iter().zip(&after) {
        assert_eq!(old.payload, retained.payload);
        assert_eq!(old.digest, retained.digest);
    }
    let new = &after[2];
    let value: Value = serde_json::from_slice(&new.payload).unwrap();
    assert_eq!(value["schema_version"], 2);
    assert_eq!(value["previous_event_digest"], before[1].digest);
    assert_eq!(value["facts"][0]["lifecycle_state"], "active");
    assert_eq!(value["facts"][0]["audit_time"]["paused_ms"], "0");
    assert_eq!(
        capture
            .collection(CAPTURES)
            .find_one(doc! {"_id":created})
            .await
            .unwrap()
            .unwrap(),
        original
    );

    // A new stream can commit an opening without fabricating a zero-duration fact.
    let mut promoted_fixture = fixture;
    promoted_fixture.store = store;
    let born = promoted_fixture.parent("v2-only-owner").await;
    let born_id = source_id(&born, 1);
    assert!(promoted_reader.project_one(&born_id, now()).await.unwrap());
    assert_eq!(events(&promoted_fixture, born.id.as_str()).await.len(), 1);
    let midpoint = "2026-09-05T00:00:30Z";
    promoted_fixture
        .store
        .checkpoint_usage_one(born.id.as_str(), midpoint)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 2), now())
        .await
        .unwrap());
    let born_events = events(&promoted_fixture, born.id.as_str()).await;
    assert_eq!(born_events.len(), 2);
    let first: Value = serde_json::from_slice(&born_events[0].payload).unwrap();
    assert_eq!(first["schema_version"], 2);
    assert_eq!(first["kind"], "stream_open");

    let mut renamed = born.clone();
    renamed.name = "same-second-rename".into();
    renamed.revision += 1;
    renamed.updated_at = midpoint.into();
    promoted_fixture
        .store
        .save_sandbox(born.revision, renamed)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 3), now())
        .await
        .unwrap());
    assert_eq!(events(&promoted_fixture, born.id.as_str()).await.len(), 2);
    promoted_fixture
        .store
        .checkpoint_usage_one(born.id.as_str(), MINUTE)
        .await
        .unwrap();
    assert!(promoted_reader
        .project_one(&source_id(&born, 4), now())
        .await
        .unwrap());
    assert!(promoted_reader
        .backfill_completeness(&born_events[0].stream_id)
        .await
        .unwrap());
    let pending = promoted_reader
        .completeness_delivery_page("")
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    let attempt = promoted_reader
        .claim_completeness(&pending[0], &"a".repeat(64))
        .await
        .unwrap()
        .unwrap();
    let statement = crate::sandbox_usage_export::completeness_contract::Statement::from_value(
        serde_json::from_slice(&attempt.payload).unwrap(),
    )
    .unwrap();
    assert_eq!(statement.capture_revision.0, 4);
    assert_eq!(statement.timeline.len(), 2);
    assert_eq!(
        statement.timeline[0].interval.end_ms,
        statement.timeline[1].interval.start_ms
    );
    promoted_fixture.db.drop().await.unwrap();
}
