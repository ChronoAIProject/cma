use cma_core_store::CoreStore;
use layer2_core::sandbox::{
    store::{SandboxAdmissionReplay, SandboxStoreError},
    SandboxOrigin,
};
use layer2_core::SubjectId;
use mongodb::{
    bson::{doc, Document},
    Client,
};

fn report_selected_row(value: &Document) -> Result<SandboxAdmissionReplay, SandboxStoreError> {
    Err(SandboxStoreError::Corrupt(
        value.get_str("_id").unwrap().to_owned(),
    ))
}

fn unexpected_decode(_: &Document) -> Result<SandboxAdmissionReplay, SandboxStoreError> {
    panic!("only a unique matching row may reach the decoder")
}

#[tokio::test]
#[ignore = "requires disposable Mongo fixture"]
async fn replay_reads_both_owner_paths_and_refuses_ambiguity_before_decode() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_replay_custody_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = CoreStore::new(database.clone());
    let rows = database.collection::<Document>("sandboxes");
    rows.insert_many([
        doc! {
            "_id": "indexed",
            "owner": "index-owner", "origin_type": "trigger", "origin_launch_id": "launch-01",
            "record": { "owner": "foreign-owner", "origin": { "type": "manual" } },
        },
        doc! {
            "_id": "embedded",
            "owner": "foreign-owner", "origin_type": "trigger", "origin_launch_id": "launch-02",
            "record": { "owner": "embedded-owner", "origin": { "type": "trigger", "launch_id": "launch-01" } },
        },
    ])
    .await
    .unwrap();

    let origin = SandboxOrigin::Trigger {
        launch_id: "launch-01".into(),
    };
    for (owner, expected) in [("index-owner", "indexed"), ("embedded-owner", "embedded")] {
        assert!(matches!(
            store.read_sandbox_admission_origin(
                &SubjectId::new(owner), &origin, std::convert::identity, report_selected_row,
            ).await,
            Err(SandboxStoreError::Corrupt(ref reason)) if reason == expected
        ));
    }
    assert!(store
        .read_sandbox_admission_origin(
            &SubjectId::new("foreign-owner"),
            &origin,
            std::convert::identity,
            unexpected_decode,
        )
        .await
        .unwrap()
        .is_none());

    rows.insert_one(doc! {
        "_id": "duplicate",
        "record": { "owner": "index-owner", "origin": { "type": "trigger", "launch_id": "launch-01" } },
    })
    .await
    .unwrap();
    assert!(matches!(
        store.read_sandbox_admission_origin(
            &SubjectId::new("index-owner"), &origin, std::convert::identity, unexpected_decode,
        ).await,
        Err(SandboxStoreError::Corrupt(ref reason)) if reason == "multiple sandboxes claim one admission origin"
    ));
    database.drop().await.unwrap();
}
