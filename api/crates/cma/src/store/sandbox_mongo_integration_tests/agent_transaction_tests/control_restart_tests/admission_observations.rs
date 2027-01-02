use super::*;
use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
use cma_core_store::credit_standing::CreditAdmission;
use mongodb::options::ClientOptions;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn restart_admission_passes_through_a_corrupt_credit_parent_even_for_replay() {
    let (client, name) = database("restart_admission_credit_read").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let admission = request(&stopped, &source, "restart-credit-read", [6; 32]);

    // Credit checks are genuinely absent while the provider is unconfigured.
    let accepted = store
        .schedule_agent_restart(admission.clone())
        .await
        .unwrap();
    store
        .install_credit_standing(Arc::new(FreshRuntimeStanding::new(
            CreditAdmission::Allowed,
        )))
        .unwrap();
    let selector = doc! {"_id": stopped.sandbox_id.as_str()};
    store
        .sandboxes
        .update_one(
            selector.clone(),
            doc! {"$set": {"record": "invalid credit parent"}},
        )
        .await
        .unwrap();
    let parent = store.sandboxes.find_one(selector).await.unwrap().unwrap();
    let SandboxStoreError::Corrupt(detail) =
        crate::store::sandboxes::read_sandbox(&parent).unwrap_err()
    else {
        panic!("credit parent fixture must fail the Sandbox decoder");
    };
    assert_eq!(
        store.schedule_agent_restart(admission).await,
        Err(AgentControlStoreError::Corrupt(detail))
    );
    assert_eq!(
        store
            .get_agent(&stopped.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        accepted.revision
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn restart_admission_preserves_the_exhausted_transaction_start_error() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin_client = Client::with_uri_str(&uri).await.unwrap();
    let admin = admin_client.database("admin");
    let name = format!(
        "restart_admission_start_{}_{}",
        std::process::id(),
        DATABASE_SEQUENCE.fetch_add(1, Ordering::Relaxed),
    );
    crate::store::migrations::prepare_bindings_for_test(&admin_client.database(&name)).await;
    crate::store::MongoOperationStore::open_for_test(&admin_client, &name)
        .await
        .unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.default_database = Some(name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (stopped, source) = stopped_agent(&store).await;
    let admission = request(&stopped, &source, "restart-start-error", [5; 32]);
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": "alwaysOn",
            "data": {
                "failCommands": ["aggregate"],
                "appName": &name,
                "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"],
            },
        })
        .await
        .unwrap();
    let result = store.schedule_agent_restart(admission.clone()).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(
        matches!(
            result,
            Err(AgentControlStoreError::Unavailable(ref detail)) if detail.contains("112")
        ),
        "{result:?}"
    );
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
    store.schedule_agent_restart(admission).await.unwrap();
    admin_client.database(&name).drop().await.unwrap();
}
