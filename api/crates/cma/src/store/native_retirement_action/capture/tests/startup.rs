use super::*;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore, SandboxStoreError};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_snapshot_failure_preserves_the_original_error_and_never_wakes() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("b5_snapshot_failure_{}", uuid::Uuid::new_v4().simple());
    let admin = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database("admin");
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    crate::store::transaction_barrier::bind(&mut options, &name);
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let member = store
        .seed_native_retirement_fixture("sbx_retirement_snapshot_failure")
        .await;
    let before = store.get_sandbox(&member.sandbox_id).await.unwrap();
    let events = store
        .sandbox_events(&member.sandbox_id, 0, 20)
        .await
        .unwrap();
    let request = RetireRequest {
        sandbox_id: &member.sandbox_id,
        owner: &member.owner,
        op_id: "retire-after-snapshot",
        member: "fixture-manager",
        now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
    };
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "failCommands": ["aggregate"],
                "appName": &name,
                "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"],
            },
        })
        .await
        .unwrap();
    let mut wakes = 0;
    // Scoped retirement opens a snapshot barrier before applying its work fence.
    let result = crate::store::work_publication::scope(
        &store,
        store.seal_retirement_with_wake(&request, |_, _| wakes += 1),
    )
    .await;
    admin
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(
        matches!(&result, Err(SandboxStoreError::Unavailable(detail)) if detail.contains("WriteConflict")),
        "{result:?}"
    );
    assert_eq!(wakes, 0);
    assert_eq!(store.get_sandbox(&member.sandbox_id).await.unwrap(), before);
    assert_eq!(
        store
            .sandbox_events(&member.sandbox_id, 0, 20)
            .await
            .unwrap(),
        events
    );
    assert!(matches!(
        crate::store::work_publication::scope(
            &store,
            store.seal_retirement_with_wake(&request, |_, _| wakes += 1)
        )
        .await
        .unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    assert_eq!(wakes, 1);
    client.database(&name).drop().await.unwrap();
}
