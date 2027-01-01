use cma_core_store::{sandbox_storage::exclusive_sessions::ExclusiveSessionError, CoreStore};
use cma_kit_mongo::session::start_snapshot_transaction;
use layer2_core::sandbox::{
    store::{DesktopSessionRequest, SandboxStoreError},
    RuntimeBinding,
};
use layer2_core::SandboxId;
use mongodb::{
    bson::{self, doc, Document},
    Client,
};

#[tokio::test]
#[ignore = "requires disposable Mongo fixture"]
async fn desktop_reclaim_uses_latest_lease_and_deletes_only_the_claimed_sandboxes_rows() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_desktop_reclaim_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = CoreStore::new(database.clone());
    let request = DesktopSessionRequest {
        sandbox_id: SandboxId("sbx_claimed".into()),
        session_id: "new-desktop".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "version".into(),
            provision_generation: None,
            bound_at: "2026-01-01T00:00:00Z".into(),
        },
    };
    database
        .collection::<Document>("sandboxes")
        .insert_one(doc! {
            "_id": "sbx_claimed", "status": "active", "document_schema_version": 1_i64,
            "record": { "runtime": bson::serialize_to_bson(&request.runtime).unwrap() },
            "desktop_session_epoch": 7_i64,
        })
        .await
        .unwrap();
    let sessions = database.collection::<Document>("sandbox_sessions");
    let expired = "1970-01-01T00:00:01Z";
    sessions
        .insert_many([
            doc! { "_id": "old", "sandbox_id": "sbx_claimed", "lease_expires_at": expired },
            doc! { "_id": "live", "sandbox_id": "sbx_claimed", "lease_expires_at": "2999-01-01T00:00:00Z" },
            doc! { "_id": "other", "sandbox_id": "sbx_other", "lease_expires_at": expired },
        ])
        .await
        .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .claim_exclusive_desktop_in(&request, None, &mut session, std::convert::identity)
            .await,
        Err(ExclusiveSessionError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        sessions
            .count_documents(doc! { "sandbox_id": "sbx_claimed" })
            .await
            .unwrap(),
        2
    );

    sessions
        .update_one(
            doc! { "_id": "live" },
            doc! { "$set": { "lease_expires_at": expired } },
        )
        .await
        .unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    let authority = match store
        .claim_exclusive_desktop_in(&request, None, &mut session, std::convert::identity)
        .await
    {
        Ok(authority) => authority,
        Err(ExclusiveSessionError::Domain(error)) => panic!("unexpected claim refusal: {error}"),
        Err(ExclusiveSessionError::Driver(error)) => panic!("claim query failed: {error}"),
    };
    session.commit_transaction().await.unwrap();
    assert_eq!(authority.epoch, 8);
    let newest = sessions
        .find_one(doc! { "sandbox_id": "sbx_claimed" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(newest.get_str("_id").unwrap(), "new-desktop");
    assert_eq!(newest.get_i64("epoch").unwrap(), 8);
    assert_eq!(
        newest.get_i64("expires_at_ms").unwrap(),
        authority.expires_at_ms
    );
    assert_eq!(
        sessions
            .count_documents(doc! { "sandbox_id": "sbx_claimed" })
            .await
            .unwrap(),
        1
    );
    assert!(sessions
        .find_one(doc! { "_id": "other", "sandbox_id": "sbx_other", "lease_expires_at": expired })
        .await
        .unwrap()
        .is_some());
    database.drop().await.unwrap();
}
