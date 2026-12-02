use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{AgentStore as _, SandboxStoreError};
use mongodb::bson::{doc, Document, RawDocumentBuf};
use mongodb::Database;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_stop_intent() {
    refuses_publication(doc! {"record.requested_stop_reason": "owner"}).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_stopped_child() {
    refuses_publication(doc! {
        "status": "stopped",
        "work_pending": false,
        "record.status": "stopped",
        "record.stop_reason": "owner",
        "record.stopped_at": layer2_core::now_rfc3339(),
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_open_conversation() {
    refuses_publication(doc! {
        "record.conversation.conversation_id": "already-open",
        "record.conversation.runtime_generation": 1_i64,
        "runtime_generation": 1_i64,
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_conversation_id_without_generation() {
    refuses_publication(doc! {"record.conversation.conversation_id": "already-open"}).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_conversation_generation_without_id() {
    refuses_publication(doc! {
        "record.conversation.runtime_generation": 1_i64,
        "runtime_generation": 1_i64,
    })
    .await;
}

async fn refuses_publication(fields: Document) {
    let fixture = PreparedTransferFixture::new().await;
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": fixture.agent_id.as_str()};
    let admitted = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let change = agents
        .update_one(filter.clone(), doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(change.modified_count, 1);
    assert!(fixture
        .store
        .get_agent(&fixture.agent_id)
        .await
        .unwrap()
        .is_some());

    let before = snapshot(&fixture.database).await;
    let result = fixture.publish(fixture.result()).await;
    let after = snapshot(&fixture.database).await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    for ((name, rows), (after_name, after_rows)) in before.iter().zip(&after) {
        assert_eq!(name, after_name);
        assert_eq!(rows, after_rows, "publication changed {name}");
    }
    assert_eq!(before.len(), after.len(), "publication changed collections");

    // The same receipt must succeed once the original child is restored.
    assert_eq!(
        agents
            .replace_one(filter, admitted)
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert_eq!(
        fixture.publish(fixture.result()).await.unwrap(),
        Confirmed::Applied(())
    );
    fixture.database.drop().await.unwrap();
}

async fn snapshot(database: &Database) -> Vec<(String, Vec<RawDocumentBuf>)> {
    let mut names = database.list_collection_names().await.unwrap();
    names.sort_unstable();
    let mut snapshot = Vec::new();
    for name in names {
        let rows = database
            .collection::<RawDocumentBuf>(&name)
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        snapshot.push((name, rows));
    }
    snapshot
}
