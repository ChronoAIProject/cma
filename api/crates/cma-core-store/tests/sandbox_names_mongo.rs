use cma_core_store::CoreStore;
use cma_kit_mongo::session::start_snapshot_transaction;
use layer2_core::sandbox::store::SandboxAdmissionName;
use mongodb::{
    bson::{doc, DateTime, Document},
    Client,
};

#[tokio::test]
#[ignore = "requires disposable Mongo fixture"]
async fn sandbox_name_suffix_reads_the_owners_uncommitted_live_names() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_names_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection("sandboxes").await.unwrap();
    let store = CoreStore::new(database.clone());
    let mut admission = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut admission).await.unwrap();
    database
        .collection::<Document>("sandboxes")
        .insert_many([
            doc! { "_id": "first", "owner": "owner", "name": "research", "retired_at": null },
            doc! { "_id": "second", "owner": "owner", "name": "research-2", "retired_at": null },
            doc! { "_id": "retired", "owner": "owner", "name": "research-3",
            "retired_at": DateTime::from_millis(12_000) },
            doc! { "_id": "other", "owner": "other", "name": "research-3", "retired_at": null },
        ])
        .session(&mut admission)
        .await
        .unwrap();

    let base = SandboxAdmissionName::Allocate("research".into());
    assert_eq!(
        store
            .choose_sandbox_name(&mut admission, "owner", &base)
            .await
            .unwrap()
            .as_deref(),
        Some("research-3")
    );
    let exact = SandboxAdmissionName::Exact("research-2".into());
    assert_eq!(
        store
            .choose_sandbox_name(&mut admission, "owner", &exact)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .choose_sandbox_name(&mut admission, "other", &exact)
            .await
            .unwrap()
            .as_deref(),
        Some("research-2")
    );

    let mut observer = client.start_session().await.unwrap();
    assert_eq!(
        store
            .choose_sandbox_name(&mut observer, "owner", &base)
            .await
            .unwrap()
            .as_deref(),
        Some("research")
    );
    admission.abort_transaction().await.unwrap();
    database.drop().await.unwrap();
}
