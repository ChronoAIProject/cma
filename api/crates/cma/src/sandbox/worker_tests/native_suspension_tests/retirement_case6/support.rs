use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn open_manager(
    database: &mongodb::Database,
    member: &str,
    relay: String,
) -> (
    Arc<crate::store::MongoSandboxStore>,
    Arc<crate::agent_manager::AgentManager>,
) {
    register_manager(
        database,
        member,
        relay,
        layer2_core::agent_ownership::MaintenancePolicy::ContainFailures,
        crate::agent_lifecycle::LifecycleDrain::fixture(1),
    )
    .await
}

pub(super) async fn register_manager(
    database: &mongodb::Database,
    member: &str,
    relay: String,
    policy: layer2_core::agent_ownership::MaintenancePolicy,
    lifecycle: crate::agent_lifecycle::LifecycleDrain,
) -> (
    Arc<crate::store::MongoSandboxStore>,
    Arc<crate::agent_manager::AgentManager>,
) {
    use crate::agent_manager::AgentManager;
    use crate::store::MongoSandboxStore;

    let store = Arc::new(
        MongoSandboxStore::open(database.client(), database.name())
            .await
            .unwrap()
            .enable_agent_ownership(member.into())
            .await
            .unwrap(),
    );
    let manager = AgentManager::register_with_policy(
        store.clone(),
        Arc::new(LiveAgentRegistry::default()),
        relay,
        4,
        false,
        policy,
    )
    .await
    .unwrap();
    manager.register_lifecycle(lifecycle).unwrap();
    manager.activate().await.unwrap();
    (store, manager)
}

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn seed_accepted_mint(
    database: &mongodb::Database,
    sandbox: &Sandbox,
    op_id: &str,
) {
    seed_accepted_mint_at_issuer(database, sandbox, op_id, &"a".repeat(64)).await;
}

pub(super) async fn seed_accepted_mint_at_issuer(
    database: &mongodb::Database,
    sandbox: &Sandbox,
    op_id: &str,
    issuer: &str,
) {
    use mongodb::bson::{doc, Document};

    let mut session = database.client().start_session().await.unwrap();
    session
        .start_transaction()
        .write_concern(mongodb::options::WriteConcern::majority())
        .await
        .unwrap();
    // Seed the retained writer floor together with the accepted mint so a
    // freshly started Manager applies the same startup checks as production.
    let floor = doc! {
        "_id": "ordinary-work-writer-floor-v1",
        "document_schema_version": 3_i64,
        "protocol": "ordinary-work-renewed-v1",
    };
    database
        .collection::<Document>("sandbox_credentials")
        .update_one(floor.clone(), doc! {"$setOnInsert": floor})
        .upsert(true)
        .session(&mut session)
        .await
        .unwrap();
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": sandbox.id.as_str(), "document_schema_version": 1_i64, "record": {
                "operation_id": op_id, "sandbox_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": issuer,
                              "request_digest": "b".repeat(64) },
                "original_holder": "fixture-create-manager", "original_fence": 1_i64,
                "created_at": &sandbox.created_at, "next_check_at": &sandbox.created_at,
                "state": "accepted",
            },
        })
        .session(&mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
}
