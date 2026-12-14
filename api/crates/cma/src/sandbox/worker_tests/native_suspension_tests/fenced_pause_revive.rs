use super::nonexecuting_recovery_tests::fenced_native::FencedNativeFixture;
use super::*;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::MongoProfileStore;
use layer2_core::profiles::store::WorkspaceProfileStore as _;
use layer2_core::sandbox::store::{AgentLogStore, WorktreeStore};
use layer2_core::sandbox::{Agent, AgentLogKind, Workspace, Worktree};

#[path = "financial_idempotency.rs"]
mod financial_idempotency;
pub(in crate::sandbox) use financial_idempotency::suspend_and_lose_reply;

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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_revives_a_retained_paused_sandbox_without_a_stored_owner_epoch() {
    use mongodb::bson::{doc, Bson, Document};

    let mut fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let different_default = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let created = fixture.create_with_empty_bootstrap_roster().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let conversation = agent.conversation.conversation_id.as_deref().unwrap();
    let slot = layer3_adapter::AgentSlot::new(agent.id.to_string());
    let before = fixture.backend().snapshot().await;
    assert_eq!(before.agents[&slot].0.to_string(), conversation);
    let paused = fixture.pause(&active).await;
    let source = paused.retained_runtime_binding().unwrap();
    assert_eq!(Some(source), active.runtime.as_ref());
    let parked = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(
        parked.conversation.conversation_id.as_deref(),
        Some(conversation)
    );

    // Reproduce a pre-upgrade Mongo document. Its retained Home still knows
    // the incumbent that last ran this conversation.
    let rows = fixture.database().collection::<Document>("sandboxes");
    let key = doc! { "_id": paused.id.as_str(), "status": "paused" };
    let row = rows.find_one(key.clone()).await.unwrap().unwrap();
    let epoch = row
        .get_i64("owner_epoch")
        .or_else(|_| row.get_i32("owner_epoch").map(i64::from))
        .unwrap();
    assert!(epoch > 0);
    let incumbent = crate::dependency_test_support::owner_epoch_contract::owner(
        &paused,
        &paused.operation_lease().unwrap().owner_member,
        u64::try_from(epoch).unwrap(),
        source,
    );
    fixture
        .backend()
        .retained_home_owner
        .set(incumbent)
        .unwrap();
    let mut exact = key.clone();
    exact.insert("owner_epoch", epoch);
    assert_eq!(
        rows.update_one(exact, doc! { "$unset": { "owner_epoch": "" } })
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert!(!rows
        .find_one(key)
        .await
        .unwrap()
        .unwrap()
        .contains_key("owner_epoch"));

    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let ctx = fixture.context(&paused.id).await;
    assert_eq!(ctx.owner_epoch, 0);
    let admitted = rows
        .find_one(doc! { "_id": paused.id.as_str(), "status": "reviving" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.get("owner_epoch"), Some(&Bson::Null));
    for field in [
        "op_runtime_transition_permit",
        "op_revive_dispatch",
        "op_revive_rollback_suspend_permit",
    ] {
        assert!(
            !admitted.contains_key(field),
            "unexpected preexisting {field}"
        );
    }

    let inputs = fixture
        .store
        .read_retained_revive_inputs(&ctx)
        .await
        .unwrap()
        .expect("the same live lease must see the pinned source and parked child");
    assert_eq!(inputs.sandbox.retained_runtime_binding(), Some(source));
    assert_eq!(inputs.slots.len(), 1);
    assert_eq!(inputs.slots[0].0.id, agent.id);

    // Sample the worker's exact pre-dispatch proof while the original lease
    // is live. Always drive the worker before diagnosing a missing Resume.
    let source_visible = fixture
        .store
        .read_revive_unlaunched_source(&ctx)
        .await
        .map(|source| source.is_some());
    let ran = fixture
        .worker(&different_default)
        .run_one(&paused.id, SystemTime::now())
        .await;
    assert_eq!(
        physical_count(&fixture, "resume"),
        1,
        "worker result {ran:?}, unlaunched stopped predecessor visible before dispatch: {source_visible:?}"
    );
    assert!(ran.unwrap());
    assert_eq!(physical_count(&fixture, "create"), 1);
    assert_eq!(physical_count(&fixture, "agent-receiver:batch-reopen"), 1);

    let resumed = fixture.stored(&paused.id).await;
    assert_eq!(resumed.status, SandboxStatus::Active);
    let binding = resumed.runtime.as_ref().unwrap();
    assert_eq!(binding.runtime_id, source.runtime_id);
    assert_eq!(binding.runtime_version, image);
    assert!(binding.provision_generation > source.provision_generation);
    assert_ne!(binding.boot_id, source.boot_id);
    assert_eq!(resumed.lifecycle.home, paused.lifecycle.home);
    let after = fixture.backend().snapshot().await;
    assert_eq!(after.request.image.uri, image);
    assert_eq!(after.request.volumes, before.request.volumes);
    assert_eq!(after.agents[&slot].0.to_string(), conversation);
    let reopened = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert_eq!(
        reopened.conversation.conversation_id.as_deref(),
        Some(conversation)
    );
    assert!(reopened.conversation.runtime_generation > parked.conversation.runtime_generation);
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

pub(in crate::sandbox) fn physical_count(fixture: &FencedNativeFixture, effect: &str) -> usize {
    fixture
        .provider
        .backend
        .calls
        .snapshot()
        .iter()
        .filter(|call| call.as_str() == effect)
        .count()
}
