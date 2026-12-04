//! Row 60's live inactivity sweeps over a cold Create whose Ready Workspace
//! pins one exact Agent Profile revision. No profile reconciler is composed,
//! so a removed slot stays missing through Pause admission.
use super::*;

use crate::sandbox::worker_tests::base_creation::ready_slot::start_slot_agents;
use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;
use layer2_core::sandbox::store::checkpoint_capture::profile_agents_pending;
use layer2_core::sandbox::{Agent, AgentOrigin, AgentStatus, Workspace, WorkspaceStatus};
use layer2_core::DEFAULT_AGENT_PROFILE_ID;
use mongodb::bson::{doc, Document};

/// The Agents of `sandbox`, read back from the majority store.
async fn sandbox_agents(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> Vec<Agent> {
    use layer2_core::sandbox::store::AgentStore;

    let page = fixture
        .store
        .list_agents(&sandbox.owner, &PageRequest::default())
        .await
        .unwrap();
    assert!(page.next.is_none());
    page.items
        .into_iter()
        .filter(|agent| agent.sandbox_id == sandbox.id)
        .collect()
}

/// The Create's one Ready Workspace, pinning the default Agent Profile.
async fn pinned_workspace(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> Workspace {
    use layer2_core::sandbox::store::WorkspaceStore;

    let workspaces = fixture
        .store
        .list_workspaces(&sandbox.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    let [workspace] = workspaces.as_slice() else {
        panic!("Create publishes exactly its default Workspace: {workspaces:?}");
    };
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    assert!(workspace.work_is_settled());
    let pinned = &workspace.profile.content.agent_profiles;
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id.as_str(), DEFAULT_AGENT_PROFILE_ID);
    workspace.clone()
}

/// The deterministic slot identity of the Workspace's only pin.
fn assert_slot(agent: &Agent, workspace: &Workspace) {
    let pinned = &workspace.profile.content.agent_profiles[0];
    assert_eq!(agent.workspace_id, workspace.id);
    assert_eq!(agent.profile.id, pinned.id);
    assert_eq!(agent.profile.revision, pinned.revision);
    assert_eq!(agent.origin, AgentOrigin::WorkspaceProfile { index: 0 });
    assert_eq!(
        agent.creation_key,
        format!("workspace-profile:{}:0", workspace.id)
    );
}

/// Model a Sandbox published without its roster: remove the slot Agent the
/// Create published, with its Worktree and log.
async fn remove_published_slot(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
    workspace: &Workspace,
) {
    let published = sandbox_agents(fixture, sandbox).await;
    let [slot] = published.as_slice() else {
        panic!("Create publishes exactly the pinned slot Agent: {published:?}");
    };
    assert_slot(slot, workspace);
    assert_eq!(slot.status, AgentStatus::Starting);
    let database = fixture.database();
    let filter = doc! {"sandbox_id": sandbox.id.as_str()};
    for collection in ["agents", "worktrees"] {
        database
            .collection::<Document>(collection)
            .delete_many(filter.clone())
            .await
            .unwrap();
    }
    database
        .collection::<Document>("agent_log")
        .delete_many(doc! {"agent_id": slot.id.as_str()})
        .await
        .unwrap();
    assert!(sandbox_agents(fixture, sandbox).await.is_empty());
}

/// The Sandbox's raw Worktree rows and its Agents' log history, in key order.
async fn history_rows(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
) -> (Vec<Document>, Vec<Document>) {
    use futures_util::TryStreamExt as _;

    let agents = sandbox_agents(fixture, sandbox).await;
    let ids: Vec<&str> = agents.iter().map(|agent| agent.id.as_str()).collect();
    let database = fixture.database();
    let mut rows = Vec::new();
    for (collection, filter) in [
        ("worktrees", doc! {"sandbox_id": sandbox.id.as_str()}),
        ("agent_log", doc! {"agent_id": {"$in": ids}}),
    ] {
        let found = database
            .collection::<Document>(collection)
            .find(filter)
            .sort(doc! {"_id": 1})
            .await
            .unwrap();
        rows.push(found.try_collect::<Vec<_>>().await.unwrap());
    }
    let log = rows.pop().unwrap();
    (rows.pop().unwrap(), log)
}

/// One arm: the same quiet manual Agent, recorded activity, live threshold
/// change and sweeps as row 60. Only the pinned slot differs.
pub(super) async fn exercise_pinned_roster_inactivity(complete: bool) {
    use crate::sandbox::worker_tests::native_suspension_tests::runtime_image;
    use layer2_core::sandbox::store::{
        AgentLogStore, AgentStore, SandboxEventStore, WorkspaceStore, WorktreeStore,
    };
    use layer2_core::sandbox::AgentLogKind;
    use layer2_core::{ActivityService, PlatformSettingsService, PlatformSettingsStore};

    let fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let created = fixture.create_with_default_profile_agent().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let workspace = pinned_workspace(&fixture, &active).await;
    if complete {
        assert_eq!(start_slot_agents(&fixture, &active).await, 1);
    } else {
        remove_published_slot(&fixture, &active, &workspace).await;
    }
    let active = fixture.stored(&active.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    let slots = sandbox_agents(&fixture, &active).await;
    if complete {
        // Quiet, settled and Ready: the roster is the determining condition.
        let [slot] = slots.as_slice() else {
            panic!("exactly the pinned slot Agent: {slots:?}");
        };
        assert_slot(slot, &workspace);
        assert_eq!(slot.status, AgentStatus::Ready);
        assert!(slot.conversation.active_turn.is_none());
        assert!(slot.work.is_settled());
    } else {
        assert!(slots.is_empty());
    }

    let now = SystemTime::now();
    let mut agent = lifecycle_queue_tests::ready_agent(&active, now);
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    fixture.store.create_agent(agent.clone()).await.unwrap();
    fixture
        .store
        .create_worktree(layer2_core::sandbox::Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            name: "manual".into(),
            path: "/home/cma/manual/.worktrees/manual".into(),
            branch: format!("cma/{}", agent.id),
            base_commit: "a".repeat(40),
            status: layer2_core::sandbox::WorktreeStatus::Ready,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    fixture
        .store
        .append_agent_log(
            &agent.id,
            rfc3339_at(now),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .last_seq,
        1
    );
    // The manual Agent supplies activity evidence and never fills the slot.
    let agents = sandbox_agents(&fixture, &active).await;
    assert_eq!(agents.len(), slots.len() + 1);
    assert_eq!(profile_agents_pending(&workspace, &agents), !complete);

    let database = fixture.database();
    let config = crate::config::configured_fixture(&[("CHRONO_SANDBOX_IMAGE", &image)]).unwrap();
    let stores = crate::store::MongoStores::open(
        database.client().clone(),
        database.name(),
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(crate::store::RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    let initial = stores.settings.read().await.unwrap();
    let mut settings = initial.settings;
    settings.inactivity.auto_pause_enabled = true;
    settings.inactivity.pause_after_seconds = 900;
    settings.inactivity.grace_started_at = Some(rfc3339_at(now - Duration::from_secs(3600)));
    let initial = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    let policy = Arc::new(crate::sandbox::LiveSandboxPolicy::new(
        Arc::new(PlatformSettingsService::new(
            stores.settings.clone(),
            ActivityService::new(stores.activity.clone()),
        )),
        fixture.policy().baseline_services,
    ));
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        900
    );
    // No profile reconciler: nothing can fill a missing slot before admission.
    let reconciler = SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&image),
        policy.clone(),
        "test".into(),
    );
    let swept_at = now + Duration::from_secs(800);
    assert!(reconciler.run_due(swept_at).await.unwrap());
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );
    settings.inactivity.pause_after_seconds = 600;
    let updated = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    assert_eq!(updated.revision, initial.revision + 1);
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        600
    );

    if complete {
        let parent = fixture.stored(&active.id).await;
        let children = sandbox_agents(&fixture, &active).await;
        let history = history_rows(&fixture, &active).await;
        assert!(reconciler.run_due(swept_at).await.unwrap());
        let pausing = fixture.stored(&active.id).await;
        assert_eq!(pausing.status, SandboxStatus::Pausing);
        assert_parked_lineage(&fixture, &parent, &pausing, &children, history).await;
        assert_eq!(
            pausing.in_flight_operation().unwrap().op_kind,
            MajorOpKind::PauseSandbox
        );
        assert!(pausing
            .lifecycle
            .paused_notice
            .as_deref()
            .is_some_and(|notice| notice.contains("10 minutes")));
        let parked = sandbox_agents(&fixture, &active).await;
        assert_eq!(parked.len(), 2);
        assert!(
            parked
                .iter()
                .all(|agent| agent.status == AgentStatus::Paused),
            "{parked:?}"
        );
        assert!(!profile_agents_pending(&workspace, &parked));
    } else {
        let parent = fixture.stored(&active.id).await;
        let children = sandbox_agents(&fixture, &active).await;
        let pinned = fixture.store.get_workspace(&workspace.id).await.unwrap();
        let events = fixture
            .store
            .sandbox_events(&active.id, 0, 200)
            .await
            .unwrap();
        let (worktrees, log) = history_rows(&fixture, &active).await;
        assert_eq!(worktrees.len(), children.len());
        assert!(!log.is_empty());
        // The admitted attempt reaches the roster check and is refused.
        assert_eq!(
            reconciler.run_due(swept_at).await,
            Err(SandboxStoreError::Conflict)
        );
        let refused = fixture.stored(&active.id).await;
        assert_eq!(refused.status, SandboxStatus::Active);
        assert!(refused.in_flight_operation().is_none());
        assert!(refused
            .operation_lease()
            .is_none_or(|lease| lease.op_kind != MajorOpKind::PauseSandbox));
        assert!(refused.lifecycle.paused_notice.is_none());
        assert_eq!(refused, parent);
        assert_eq!(sandbox_agents(&fixture, &active).await, children);
        assert_eq!(
            fixture.store.get_workspace(&workspace.id).await.unwrap(),
            pinned
        );
        assert_eq!(
            fixture
                .store
                .sandbox_events(&active.id, 0, 200)
                .await
                .unwrap(),
            events
        );
        assert_eq!(history_rows(&fixture, &active).await, (worktrees, log));
    }
    fixture.finish().await;
}

/// The admitted inactivity Pause is the parent's next operation, and it parks
/// every child under that same admission: each Agent keeps its lineage, gains
/// exactly one revision and command fence, is fenced by the store's successor
/// of the parent's Pause lease, and its durable log gains exactly the parking
/// entries ending in its Paused transition. Worktrees and every earlier raw
/// log row are unchanged.
async fn assert_parked_lineage(
    fixture: &FencedNativeFixture,
    parent: &Sandbox,
    pausing: &Sandbox,
    children: &[Agent],
    (worktrees, log): (Vec<Document>, Vec<Document>),
) {
    use layer2_core::sandbox::store::AgentLogStore as _;

    let previous = parent.operation_lease().unwrap();
    let admitted = pausing.in_flight_operation().unwrap();
    assert_ne!(admitted.op_id, previous.op_id);
    assert_eq!(admitted.originating_fence(), previous.op_fence + 1);
    let parked = sandbox_agents(fixture, pausing).await;
    assert_eq!(parked.len(), children.len());
    for before in children {
        let after = parked.iter().find(|agent| agent.id == before.id).unwrap();
        let lineage = |agent: &Agent| {
            (
                agent.worktree_id.clone(),
                agent.workspace_id.clone(),
                agent.sandbox_id.clone(),
                agent.owner.clone(),
                agent.creation_key.clone(),
                agent.creation_fingerprint.clone(),
                agent.profile.clone(),
                agent.origin.clone(),
                agent.created_at.clone(),
            )
        };
        assert_eq!(lineage(after), lineage(before), "{after:?}");
        assert_eq!(after.status, AgentStatus::Paused, "{after:?}");
        assert_eq!(after.work.next_fence, before.work.next_fence + 1);
        assert_eq!(after.revision, before.revision + 1, "{after:?}");
        // Pause admission fences each parked child with the successor of the
        // parent's admitted Pause (`paused_agent_successor`): the same
        // operation, kind and owner member, the parent's deadline (admitted at
        // deadline minus the kind's budget, plus that budget), at the child's
        // own next operation fence.
        let lease = after.operation_lease().expect("parked under the Pause");
        assert_eq!(lease.op_id, admitted.op_id, "{after:?}");
        assert_eq!(lease.op_kind, admitted.op_kind, "{after:?}");
        assert_eq!(lease.owner_member, admitted.owner_member, "{after:?}");
        assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms, "{after:?}");
        assert_eq!(lease.op_fence, before.operation_fence() + 1, "{after:?}");
        assert_eq!(after.operation_fence(), lease.op_fence, "{after:?}");
        assert!(after.work.lease.is_none(), "{after:?}");
        let last = before.conversation.last_seq;
        assert!(after.conversation.last_seq > last, "{after:?}");
        // The durable log, whatever its storage format, gains exactly the
        // parking entries, the last being this child's Paused transition.
        let entries = fixture.store.agent_log(&after.id, last, 200).await.unwrap();
        let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq).collect();
        let expected: Vec<u64> = (last + 1..=after.conversation.last_seq).collect();
        assert_eq!(seqs, expected, "{entries:?}");
        let paused = layer2_core::sandbox::AgentLogKind::StatusChanged {
            from: before.status,
            to: AgentStatus::Paused,
        };
        assert_eq!(entries.last().map(|entry| &entry.kind), Some(&paused));
    }
    let (now_worktrees, now_log) = history_rows(fixture, pausing).await;
    assert_eq!(now_worktrees, worktrees);
    // Every earlier raw log row is retained exactly.
    assert!(log.iter().all(|row| now_log.contains(row)), "{now_log:?}");
}
