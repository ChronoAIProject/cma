use super::{doc, MongoSandboxStore, RetirementApplyError, SandboxStoreError};
use crate::store::native_retirement_action::record_agent_retirement_settlement;
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use crate::store::sandbox_mongo::start_transaction;
use mongodb::Client;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retired_agent_settlement_requires_exact_terminal_revision_and_lease() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("b5_child_settlement_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = active_sandbox("sbx_retirement_marker");
    let mut agent = ready_agent(&parent, "agt_retirement_marker");
    agent.revision = 7;
    let id = doc! {"_id": agent.id.as_str()};
    let lease = doc! {"op_id": "fixture-retirement", "owner_member": "fixture-manager"};
    let mut retained_lease = lease.clone();
    retained_lease.insert("op_fence", 4_i64);
    let row = doc! {
        "_id": agent.id.as_str(),
        "status": "deleted",
        "revision": 7_i64,
        "op_lease": &retained_lease,
    };
    store.agents.insert_one(&row).await.unwrap();

    for (case, change) in [
        ("different terminal status", doc! {"status": "retired"}),
        ("successor revision", doc! {"revision": 8_i64}),
        ("double revision", doc! {"revision": 7.0}),
        ("successor fence", doc! {"op_lease.op_fence": 5_i64}),
        ("double fence", doc! {"op_lease.op_fence": 4.0}),
        (
            "different owner at the same fence",
            doc! {"op_lease.owner_member": "fixture-successor"},
        ),
    ] {
        store.agents.replace_one(id.clone(), &row).await.unwrap();
        store
            .agents
            .update_one(id.clone(), doc! {"$set": change})
            .await
            .unwrap();
        let before = store.agents.find_one(id.clone()).await.unwrap();
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let outcome =
            record_agent_retirement_settlement(&store, &mut session, &agent, &lease, 4).await;
        assert!(
            matches!(
                outcome,
                Err(RetirementApplyError::Domain(SandboxStoreError::Conflict))
            ),
            "{case}: expected Conflict, got {outcome:?}",
        );
        session.commit_transaction().await.unwrap();
        assert_eq!(
            store.agents.find_one(id.clone()).await.unwrap(),
            before,
            "{case}"
        );
    }

    store.agents.replace_one(id.clone(), &row).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    record_agent_retirement_settlement(&store, &mut session, &agent, &lease, 4)
        .await
        .unwrap();
    assert_eq!(
        store.agents.find_one(id.clone()).await.unwrap(),
        Some(row.clone()),
    );
    session.commit_transaction().await.unwrap();
    let mut settled = row;
    settled.insert(
        "agent_settled_operation",
        doc! {"operation_id": "fixture-retirement", "op_fence": 4_i64, "observation_generation": 7_i64},
    );
    assert_eq!(store.agents.find_one(id).await.unwrap(), Some(settled));
    client.database(&name).drop().await.unwrap();
}
