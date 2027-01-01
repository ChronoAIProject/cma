use super::*;
use mongodb::{
    bson::{doc, serialize_to_vec, Document},
    Client,
};

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn archive_inspection_binds_the_requested_sandbox_and_latest_intent() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let database = client.database(&format!(
        "archive_inspection_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = ArchiveStore { client, database };

    let temp = crate::retirement_archive::tests::Temp::new();
    let request = crate::retirement_archive::tests::request(&temp);
    let parent = doc! {"_id": &request.sandbox_id, "revision": 9_i64};
    let other_parent = doc! {"_id": "other-sandbox", "revision": 29_i64};
    let intent = |id, sandbox: &str, target, seq| {
        doc! {"_id": id, "sandbox_id": sandbox, "seq": seq,
        "record": {"kind": {"type": "status_changed", "to": target}}}
    };
    let latest = intent("latest-retiring", &request.sandbox_id, "retiring", 5_i64);

    store
        .database
        .collection::<Document>("sandboxes")
        .insert_many([parent.clone(), other_parent])
        .await
        .unwrap();
    let intents = store.database.collection::<Document>("sandbox_events");
    intents
        .insert_many([
            intent("older-retiring", &request.sandbox_id, "retiring", 2_i64),
            latest.clone(),
            intent("other-retiring", "other-sandbox", "retiring", 99_i64),
            intent("later-non-retiring", &request.sandbox_id, "active", 100_i64),
        ])
        .await
        .unwrap();

    let observed = Application.inspect(&store, &request).await.unwrap();
    assert_eq!(observed["revision"], 9);
    assert_eq!(
        observed["source_sha256"],
        digest(&serialize_to_vec(&parent).unwrap())
    );
    assert_eq!(
        observed["retirement_intent_sha256"],
        digest(&serialize_to_vec(&latest).unwrap())
    );
    intents
        .delete_many(doc! {"sandbox_id": &request.sandbox_id, "record.kind.to": "retiring"})
        .await
        .unwrap();
    assert_eq!(Application.inspect(&store, &request).await, Err(REFUSED));
    store.database.drop().await.unwrap();
}
