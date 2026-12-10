//! A portal lifecycle request reserves its Agent and first input before cold Bootstrap.
use super::*;
use layer2_core::resource_access::ResourceActor;
use layer2_core::sandbox::store::{AgentAdmissionStore, AgentStore, WorkspaceStore};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, FirstMessageRecord, WorkspaceService, WorkspaceStatus,
};
use mongodb::bson::{doc, Document};

async fn admit() -> (FencedNativeFixture, Sandbox, Agent, String) {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let db = fixture.database();
    let profiles = crate::store::MongoProfileStore::open(db.client(), db.name())
        .await
        .unwrap();
    let profile = super::super::profile_fixtures::seed_empty_workspace_profile(&profiles, 0).await;
    let mut parent = fixture.harness().create().await;
    let operation = "cold-bootstrap-with-input";
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: operation.into(),
    };
    parent.profile.content.workspace_profiles = vec![profile.clone()];
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    let parent = fixture.admit_create(parent).await;
    let workspace = WorkspaceService::new(fixture.store.clone(), Arc::new(profiles))
        .create_profile_workspace(&parent, &profile, 0)
        .await
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Preparing);
    crate::store::agent_log_segments::startup_failure::tests::configure_funding(&db, &parent.owner)
        .await;
    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "cold_bootstrap");
    input.capabilities = layer2_core::RuntimeCapabilities::new([
        layer2_core::RuntimeCapability::Conversation,
        layer2_core::RuntimeCapability::Usage,
        layer2_core::RuntimeCapability::Interrupt,
    ]);
    input.origin = AgentOrigin::Lifecycle {
        operation_id: operation.into(),
    };
    input.creation_key = format!(
        "lifecycle:{}",
        layer2_core::profiles::content_digest(&input.origin).unwrap()
    );
    input.created_by = Some(ResourceActor::Human {
        subject: parent.owner.clone(),
    });
    input.event_at = layer2_core::now_rfc3339();
    input.first_message =
        Some(FirstMessageRecord::new(&input.creation_key, "First input", &input.event_at).unwrap());
    let agent = fixture
        .store
        .admit_agent(input)
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    let row = row(&db, "agents", agent.id.as_str()).await;
    let hold = row
        .get_str("startup_command_hold")
        .expect("first input must reserve quota")
        .to_owned();
    assert_eq!(
        child_state(&db, &agent, &hold).await,
        (
            "starting".into(),
            "creating".into(),
            "pending_startup".into(),
            false
        )
    );
    (fixture, parent, agent, hold)
}

async fn row(db: &mongodb::Database, collection: &str, id: &str) -> Document {
    db.collection::<Document>(collection)
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap()
}

async fn child_state(
    db: &mongodb::Database,
    agent: &Agent,
    hold: &str,
) -> (String, String, String, bool) {
    let command = hold.strip_prefix("command:").unwrap();
    (
        row(db, "agents", agent.id.as_str())
            .await
            .get_str("status")
            .unwrap()
            .to_owned(),
        row(db, "worktrees", agent.worktree_id.as_str())
            .await
            .get_str("status")
            .unwrap()
            .to_owned(),
        row(db, "agent_commands", command)
            .await
            .get_str("status")
            .unwrap()
            .to_owned(),
        row(db, "model_budget_reservations", hold)
            .await
            .get_document("record")
            .unwrap()
            .get_document("reservation")
            .unwrap()
            .get_bool("settled")
            .unwrap(),
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_cold_parent_settles_its_existing_child_and_first_input() {
    let (fixture, parent, agent, hold) = Box::pin(admit()).await;
    let db = fixture.database();
    let now = fixture
        .store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap();
    let expired = db.collection::<Document>("sandboxes").update_one(
        doc! {"_id": parent.id.as_str(), "op_lease.op_id": &parent.operation_lease().unwrap().op_id},
        doc! {"$set": {"op_lease.deadline_at_ms": now - 1}},
    ).await.unwrap();
    assert_eq!(expired.matched_count, 1);
    let failed =
        Box::pin(fixture.drive(&parent.id, SandboxStatus::Failed, NATIVE_POOL_FIXTURE_IMAGE)).await;
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "sandbox_create_timeout"
    );
    assert_eq!(
        child_state(&db, &agent, &hold).await,
        ("failed".into(), "failed".into(), "failed".into(), true)
    );
    fixture.finish().await;
}
