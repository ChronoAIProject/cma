use super::nonexecuting_recovery_tests::fenced_native::FencedNativeFixture;
use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::MongoProfileStore;
use layer2_core::profiles::store::WorkspaceProfileStore as _;
use layer2_core::sandbox::store::{AgentLogStore, WorktreeStore};
use layer2_core::sandbox::{Agent, AgentLogKind, Workspace, Worktree};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_pause_resume_survives_lost_responses_and_each_control_plane_restart() {
    let mut fixture = FencedNativeFixture::new().await;
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let different_default = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let created = create_with_empty_bootstrap_roster(&fixture).await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    fixture.provider.harness.adapter = fixture.adapter(&image);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.provider.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    let children = [
        seed_child(&fixture, &active, 1).await,
        seed_child(&fixture, &active, 2).await,
    ];
    let original = fixture.provider.backend.snapshot().await;

    let pause = fixture
        .store
        .admit_updated_sandbox_pause_fixture(&active)
        .await;
    fixture
        .provider
        .backend
        .lose_suspend
        .store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(&image)
        .run_one(&active.id, SystemTime::now())
        .await
        .unwrap());
    let pending = fixture.stored(&active.id).await;
    assert_eq!(pending.status, SandboxStatus::Pausing);
    assert_eq!(pending.runtime, active.runtime);
    let pause_retry = retry_context(&fixture, &pause).await;
    assert!(fixture
        .store
        .read_pause_suspend_replay(&pause_retry)
        .await
        .unwrap()
        .is_some());
    assert_eq!(physical_count(&fixture, "suspend"), 1);

    let paused = fixture
        .drive(&active.id, SandboxStatus::Paused, &image)
        .await;
    assert!(paused.runtime.is_none());
    assert_eq!(paused.retained_runtime_binding(), active.runtime.as_ref());
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert!(paused.lifecycle.checkpoints.latest.is_none());
    for (before, _, _) in &children {
        let parked = fixture.store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(
            parked.conversation.conversation_id,
            before.conversation.conversation_id
        );
        assert_eq!(
            parked.conversation.runtime_generation,
            before.conversation.runtime_generation
        );
    }

    let reviving = fixture
        .store
        .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
        .await;
    let revive = fixture.context(&reviving.id).await;
    fixture
        .provider
        .backend
        .lose_resume
        .store(true, Ordering::SeqCst);
    assert!(fixture
        .worker(&different_default)
        .run_one(&active.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Reviving
    );
    let revive_retry = retry_context(&fixture, &revive).await;
    assert!(fixture
        .store
        .read_revive_resume_replay(&revive_retry)
        .await
        .unwrap()
        .is_some());
    assert_eq!(physical_count(&fixture, "resume"), 1);

    let resumed = fixture
        .drive(&active.id, SandboxStatus::Active, &different_default)
        .await;
    let previous = active.runtime.as_ref().unwrap();
    let current = resumed.runtime.as_ref().unwrap();
    assert_eq!(current.runtime_id, previous.runtime_id);
    assert_eq!(current.runtime_version, previous.runtime_version);
    assert!(current.provision_generation > previous.provision_generation);
    assert_ne!(current.boot_id, previous.boot_id);
    assert!(resumed.lifecycle.suspended_runtime.is_none());
    assert_eq!(resumed.lifecycle.home, paused.lifecycle.home);
    let restored = fixture.provider.backend.snapshot().await;
    assert_eq!(restored.workspaces, original.workspaces);
    assert_eq!(restored.worktrees, original.worktrees);
    assert_eq!(restored.homes, original.homes);
    for (before, workspace, worktree) in children {
        let after = fixture.store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Ready);
        assert_eq!(
            after.conversation.conversation_id,
            before.conversation.conversation_id
        );
        assert!(after.conversation.runtime_generation > before.conversation.runtime_generation);
        assert_eq!(
            fixture.store.get_workspace(&workspace.id).await.unwrap(),
            Some(workspace)
        );
        assert_eq!(
            fixture.store.get_worktree(&worktree.id).await.unwrap(),
            Some(worktree)
        );
    }
    for effect in ["create", "suspend", "resume"] {
        assert_eq!(physical_count(&fixture, effect), 1, "{effect}");
    }
    let calls = fixture.provider.backend.calls.snapshot();
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    fixture.finish().await;
}

async fn create_with_empty_bootstrap_roster(fixture: &FencedNativeFixture) -> Sandbox {
    let mut sandbox = fixture.provider.harness.create().await;
    let database = fixture.database();
    let profiles = MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap();
    let id = WorkspaceProfileId::generate();
    let at = layer2_core::now_rfc3339();
    profiles
        .create_workspace_profile(WorkspaceProfile {
            internal: false,
            id: id.clone(),
            owner: sandbox.owner.clone(),
            name: "Pause replay bootstrap".into(),
            description: "Bootstrap workspace for the Pause and Revive fixture.".into(),
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "workspace".into(),
                },
                name: "workspace".into(),
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            },
            draft_version: 1,
            created_at: at.clone(),
            updated_at: at.clone(),
            retired_at: None,
        })
        .await
        .unwrap();
    let revision = profiles
        .publish_workspace_profile(&id, 1, at)
        .await
        .unwrap();
    sandbox.profile.content.workspace_profiles =
        vec![WorkspaceProfileRef::new(id, revision.revision)];
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    fixture.admit_create(sandbox).await
}

async fn retry_context(
    fixture: &FencedNativeFixture,
    original: &OperationContext,
) -> OperationContext {
    let ready_at = fixture
        .retry_at(&original.sandbox_id)
        .await
        .expect("lost provider response must schedule a durable retry");
    let status =
        crate::sandbox::worker::execution::persisted_sandbox_status(original.lease.op_kind)
            .unwrap();
    let server_ms = fixture
        .store
        .sandbox_phases(status.as_str())
        .server_time_ms()
        .await
        .unwrap();
    let server_now = mongodb::bson::DateTime::from_millis(server_ms).to_system_time();
    if let Ok(wait) = ready_at.duration_since(server_now) {
        tokio::time::sleep(wait).await;
    }
    let retry = fixture.context(&original.sandbox_id).await;
    let mut expected = original.clone();
    expected.attempt += 1;
    expected.lease.lease_until_ms = retry.lease.lease_until_ms;
    assert_eq!(retry, expected);
    retry
}

async fn seed_child(
    fixture: &FencedNativeFixture,
    active: &Sandbox,
    number: u64,
) -> (Agent, Workspace, Worktree) {
    let now = SystemTime::now();
    let harness = &fixture.provider.harness;
    // Use the existing provider-side fixture to make a physical workspace,
    // worktree and conversation. Persist their exact lineage in the Mongo
    // store used by the lifecycle worker.
    let mut agent = lifecycle_recovery_tests::prepare_agent(harness, active, now, number).await;
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let events = harness.store.agent_log(&agent.id, 0, 10).await.unwrap();
    let mut workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
    let name = format!("project-{number}");
    workspace.name.clone_from(&name);
    workspace.path = worktree.path.split_once("/.worktrees/").unwrap().0.into();
    workspace.resolved_commit = Some(worktree.base_commit.clone());
    workspace.profile.content.name.clone_from(&name);
    workspace.profile.content.location = WorkspaceLocation::Directory { name };
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    fixture
        .store
        .create_workspace(workspace.clone())
        .await
        .unwrap();
    fixture
        .store
        .create_worktree(worktree.clone())
        .await
        .unwrap();
    agent.conversation.last_seq = 0;
    fixture.store.create_agent(agent.clone()).await.unwrap();
    for event in events {
        assert!(matches!(
            event.kind,
            AgentLogKind::Created { .. } | AgentLogKind::ConversationOpened { .. }
        ));
        assert_eq!(
            fixture
                .store
                .append_agent_log(&agent.id, event.appended_at, event.kind)
                .await
                .unwrap()
                .seq,
            event.seq,
        );
    }
    (
        fixture.store.get_agent(&agent.id).await.unwrap().unwrap(),
        workspace,
        worktree,
    )
}

fn physical_count(fixture: &FencedNativeFixture, effect: &str) -> usize {
    fixture
        .provider
        .backend
        .calls
        .snapshot()
        .iter()
        .filter(|call| call.as_str() == effect)
        .count()
}
