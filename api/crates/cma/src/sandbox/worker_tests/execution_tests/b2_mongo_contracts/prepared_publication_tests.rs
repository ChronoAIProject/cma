use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use futures_util::TryStreamExt;
use layer2_core::sandbox::store::{AgentStore as _, SandboxStoreError};
use mongodb::bson::{doc, serialize_to_bson, Document, RawDocumentBuf};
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_different_agent_profile() {
    let fixture = PreparedTransferFixture::new().await;
    let mut profile = fixture.lineage.agent_profile.clone();
    profile.content.system_prompt = "Changed startup instructions".into();
    profile.digest = layer2_core::profiles::content_digest(&profile.content).unwrap();
    let fields = doc! {"record.profile": serialize_to_bson(&profile).unwrap()};
    assert_refusal(fixture, fields, Refusal::DifferentProfile).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_classifies_replacement_profile_digest_before_agent_read() {
    let fixture = PreparedTransferFixture::new().await;
    let mut profile = fixture.lineage.agent_profile.clone();
    profile
        .content
        .system_prompt
        .push_str(" Changed startup instructions.");
    let actual = layer2_core::profiles::content_digest(&profile.content).unwrap();
    assert_ne!(profile.digest, actual);
    let fields = doc! {
        "record.profile": serialize_to_bson(&profile).unwrap(),
        "trigger_first_message_binding": {"schema_version": 1_i64},
    };
    assert_refusal(fixture, fields, Refusal::CorruptProfile).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_publication_refuses_corrupt_command_binding() {
    let fixture = PreparedTransferFixture::new().await;
    let fields = doc! {"trigger_first_message_binding": {"schema_version": 1_i64}};
    assert_refusal(fixture, fields, Refusal::CorruptBinding).await;
}

enum Refusal {
    ChildState,
    DifferentProfile,
    CorruptBinding,
    CorruptProfile,
}

async fn refuses_publication(fields: Document) {
    assert_refusal(
        PreparedTransferFixture::new().await,
        fields,
        Refusal::ChildState,
    )
    .await;
}

async fn assert_refusal(fixture: PreparedTransferFixture, fields: Document, refusal: Refusal) {
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": fixture.agent_id.as_str()};
    let admitted = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let change = agents
        .update_one(filter.clone(), doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(change.modified_count, 1);
    let read = fixture.store.get_agent(&fixture.agent_id).await;
    match refusal {
        Refusal::ChildState => assert!(read.unwrap().is_some()),
        Refusal::DifferentProfile => assert!(matches!(
            read,
            Err(SandboxStoreError::Corrupt(ref reason)) if reason == "command ledger is corrupt"
        )),
        Refusal::CorruptBinding => assert!(matches!(read, Err(SandboxStoreError::Corrupt(_)))),
        Refusal::CorruptProfile => assert!(matches!(
            read,
            Err(SandboxStoreError::Corrupt(ref reason))
                if reason != "Agent profile digest disagrees with its content"
        )),
    }

    let before = snapshot(&fixture.database).await;
    let result = fixture.publish(fixture.result()).await;
    let after = snapshot(&fixture.database).await;
    match refusal {
        Refusal::ChildState | Refusal::DifferentProfile => {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
        }
        Refusal::CorruptBinding => assert!(matches!(result, Err(SandboxStoreError::Corrupt(_)))),
        Refusal::CorruptProfile => assert!(matches!(
            result,
            Err(SandboxStoreError::Corrupt(ref reason))
                if reason == "Agent profile digest disagrees with its content"
        )),
    }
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
