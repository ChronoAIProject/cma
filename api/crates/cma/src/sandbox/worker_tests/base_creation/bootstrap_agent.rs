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
    Box::pin(check_cold_rollback(false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_worker_during_cold_rollback_leaves_the_reservation_for_parent_settlement() {
    Box::pin(check_cold_rollback(true)).await;
}

async fn check_cold_rollback(interleave_workspace_worker: bool) {
    use crate::sandbox::worker::fenced_timeout::{Confirmed, RollbackCause, TimeoutPersistence};
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };

    let (fixture, parent, agent, hold) = Box::pin(admit()).await;
    let db = fixture.database();
    let phases = fixture.store.sandbox_phases("provisioning");
    let now = phases.server_time_ms().await.unwrap();
    let mut timing = doc! {"$set": {"op_lease.deadline_at_ms": now - 1}};
    if interleave_workspace_worker {
        // Hold the current parent's write fence across the explicit rollback mark.
        timing.insert("$max", doc! {"op_lease.lease_until_ms": now + 5_000});
    }
    let expired = db.collection::<Document>("sandboxes").update_one(
        doc! {"_id": parent.id.as_str(), "op_lease.op_id": &parent.operation_lease().unwrap().op_id},
        timing,
    ).await.unwrap();
    assert_eq!(expired.matched_count, 1);
    if interleave_workspace_worker {
        let operation = fixture
            .store
            .read_admitted_sandbox_operation(
                &parent.id,
                layer2_core::sandbox_shard_id(parent.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            phases
                .mark_fencing_rollback(&operation, Some(RollbackCause::Deadline))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::Deadline)
        );

        let worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: fixture.store.clone(),
                adapter: fixture.adapter(NATIVE_POOL_FIXTURE_IMAGE),
            },
            WorkspaceWorkerConfig::new("workspace-worker", "test"),
        );
        let ran = worker
            .run_one(&agent.workspace_id, SystemTime::now())
            .await
            .unwrap();
        let workspace = row(&db, "workspaces", agent.workspace_id.as_str()).await;
        let claim = workspace.get_document("workspace_operation_claim").ok();
        let owner = fixture.worker(NATIVE_POOL_FIXTURE_IMAGE);
        let terminal = Box::pin(owner.run_one(&parent.id, SystemTime::now())).await;
        let status = fixture.stored(&parent.id).await.status;
        let children = child_state(&db, &agent, &hold).await;
        assert!(
            !ran && claim.is_none() && terminal.is_ok(),
            "Workspace ran={ran}, claim={claim:?}, parent attempt={terminal:?}, parent={status:?}, children={children:?}"
        );
    }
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
    assert_eq!(
        row(&db, "workspaces", agent.workspace_id.as_str())
            .await
            .get_str("status")
            .unwrap(),
        "failed"
    );
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn slow_cold_parent_gives_its_reserved_agent_the_ready_workspace_start_budget() {
    let (fixture, parent, agent, hold) = Box::pin(admit()).await;
    let before = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_secs(75)).await;
    Box::pin(fixture.drive(&parent.id, SandboxStatus::Active, NATIVE_POOL_FIXTURE_IMAGE)).await;
    let workspace = fixture
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    let ready_ms =
        i64::try_from(seconds_from_rfc3339(workspace.ready_at.as_ref().unwrap()).unwrap() * 1000)
            .unwrap();
    let mut expected = before.operation_lease().unwrap().clone();
    assert!(
        expected.deadline_at_ms < ready_ms,
        "fixture must exhaust the insertion-time budget"
    );
    assert!(
        ready_ms < parent.operation_lease().unwrap().deadline_at_ms,
        "parent must finish within its own budget"
    );
    expected.deadline_at_ms =
        ready_ms + i64::try_from(MajorOpKind::StartAgent.hard_deadline().as_millis()).unwrap();
    let published = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    let worker = super::super::lifecycle_recovery_tests::retained_agent_worker(
        &fixture,
        NATIVE_POOL_FIXTURE_IMAGE,
        Arc::new(crate::sandbox::agent_skills::EmptyAgentSkillResolver),
    )
    .await;
    let ready = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            Box::pin(worker.run_one(&agent.id, SystemTime::now()))
                .await
                .unwrap();
            let current = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
            if current.status != AgentStatus::Starting {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the composed StartAgent operation must finish within its budget");
    assert_eq!(
        ready.status,
        AgentStatus::Ready,
        "early Agent terminal outcome: {:?}",
        ready.failure
    );
    assert_eq!(
        published.operation_lease(),
        Some(&expected),
        "cold publication changes only the deadline"
    );
    let now = fixture
        .store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap();
    assert!(now < expected.deadline_at_ms);
    let (_, _, command, settled) = child_state(&fixture.database(), &agent, &hold).await;
    assert_eq!(command, "queued");
    assert!(!settled);
    fixture.finish().await;
}
