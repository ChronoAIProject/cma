use super::*;
use crate::store::{
    sandbox_mongo_integration_tests::sandbox,
    sandboxes::{sandbox_document, sandbox_indexes},
};
use layer1_public::rest::SubscriptionKeyStore;
use layer2_core::sandbox::SandboxCredentialSource;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn subscription_sign_in_checks_all_owner_sandboxes() {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("subscription_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let store = MongoSandboxCredentialStore::open_maintenance_fixture(&client, &name).await;
    use futures_util::FutureExt;
    let result = std::panic::AssertUnwindSafe(check_inventory(&store, &db))
        .catch_unwind()
        .await;
    db.drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

async fn check_inventory(store: &MongoSandboxCredentialStore, db: &mongodb::Database) {
    let owner = SubjectId::new("owner");
    let hash = "b".repeat(64);
    let outside = |id| store.outside_sandboxes(&owner, id, &hash);
    db.create_collection("sandboxes").await.unwrap();
    assert!(!outside("external").await);
    store
        .sandboxes
        .create_indexes(sandbox_indexes())
        .await
        .unwrap();
    let mut rows = Vec::new();
    for i in 0..=PAGE {
        let mut s = sandbox(&format!("sbx_{i:04}"));
        s.name = format!("research-{i}");
        s.credential.current.as_mut().unwrap().provider_key_id = format!("managed-{i}");
        rows.push(sandbox_document(&s, 0).unwrap());
    }
    let mut foreign = sandbox("sbx_foreign");
    foreign.owner = SubjectId::new("other");
    foreign.credential.current.as_mut().unwrap().provider_key_id = "external".into();
    rows.push(sandbox_document(&foreign, 0).unwrap());
    store.sandboxes.insert_many(rows).await.unwrap();
    assert!(outside("external").await);
    assert!(!outside("managed-0").await);
    let last = format!("managed-{PAGE}");
    assert!(!store.outside_sandboxes(&owner, &last, &hash).await);
    let sandbox_id = "sbx_0000";
    let filter = doc! {"_id":sandbox_id};
    let mut state = sandbox(sandbox_id).credential;
    state.key_generation += 1;
    let mut pending = state.current.clone().unwrap();
    pending.generation = state.key_generation;
    pending.provider_key_id = "next".into();
    state.pending = Some(pending);
    state.queue_revoke("old".into(), layer2_core::now_rfc3339());
    let save = |state: &SandboxCredentialState| {
        store.sandboxes.update_one(
            filter.clone(),
            doc! {"$set":{"record.credential":mongodb::bson::serialize_to_bson(state).unwrap()}},
        )
    };
    save(&state).await.unwrap();
    assert!(!outside("next").await);
    assert!(!outside("old").await);
    let mut supplied = sandbox(sandbox_id).credential;
    supplied.source = SandboxCredentialSource::Provided {
        key_sha256: hash.clone(),
    };
    supplied.current = None;
    supplied.delivered = false;
    save(&supplied).await.unwrap();
    assert!(!outside("external").await);
    assert!(
        store
            .outside_sandboxes(&owner, "external", &"c".repeat(64))
            .await
    );
    save(&state).await.unwrap();
    for collection in [SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS] {
        let rows = db.collection::<Document>(collection);
        for id in ["external".to_owned(), format!("provided-{hash}")] {
            let item =
                doc! {"sandbox_id":sandbox_id,"owner":"owner","provider_key_id":id,"generation":2};
            rows.insert_one(item.clone()).await.unwrap();
            assert!(!outside("external").await);
            rows.delete_one(item).await.unwrap();
            assert!(outside("external").await);
        }
    }
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! {"$set":{"credential_issuance_fence":1_i64}},
        )
        .await
        .unwrap();
    assert!(!outside("external").await);
    store
        .intents
        .insert_one(doc! {"_id":sandbox_id,"record":{"state":"unknown"}})
        .await
        .unwrap();
    assert!(!outside("external").await);
    let issued = doc! {
        "_id":sandbox_id,"document_schema_version":1_i64,
        "record":{"owner":"owner","sandbox_id":sandbox_id,"operation_id":"1".repeat(64),"generation":2_i64,
            "identity":{"kind":"prepared","provider_identity":"2".repeat(64),"request_digest":"3".repeat(64)},
            "original_holder":"worker","original_fence":1_i64,"created_at":layer2_core::now_rfc3339(),
            "next_check_at":layer2_core::now_rfc3339(),"state":"unknown"}
    };
    store
        .intents
        .replace_one(filter.clone(), issued)
        .await
        .unwrap();
    assert!(!outside("external").await);
    store
        .intents
        .update_one(filter.clone(), doc! {"$set":{"record.state":"accepted"}})
        .await
        .unwrap();
    assert!(outside("external").await);
    store
        .intents
        .update_one(filter, doc! {"$set":{"record.owner":"other"}})
        .await
        .unwrap();
    assert!(!outside("external").await);
}
