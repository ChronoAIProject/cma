use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::runtime_update_lifecycle_tests::{image, pause, provision, successor};
use crate::sandbox::store::{
    AgentMessageCheckpoint, SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxMutationGuard, WorktreeStore,
};
use crate::sandbox::{
    runtime_update_agents_are_idle, AgentMessageAssembly, AgentOperationIntent,
    AgentOperationRecord, AgentStopReason, AgentUpdateOutcome, Worktree, WorktreeStatus,
};

#[tokio::test]
async fn runtime_update_deleted_history_preserves_output_and_finishes_paused_on_same_home() {
    let store = InMemorySandboxStore::default();
    let mut sandbox = crate::sandbox::runtime_update_test_support::native();
    pause(&mut sandbox);
    let original_binding = sandbox.retained_runtime_binding().unwrap().clone();
    sandbox.revision = 1;
    store.create_sandbox(sandbox.clone()).await.unwrap();

    let mut deleted = stored_agent(&sandbox, "deleted", "preserved-conversation", 120);
    deleted.conversation.runtime_generation = Some(1);
    deleted.conversation.active_turn = Some(98);
    let mut operation = AgentOperationRecord::new(
        97,
        1,
        98,
        AgentOperationIntent::send_message("historical request"),
        NOW.into(),
    )
    .unwrap();
    operation.mark_execution_observed(NOW.into()).unwrap();
    deleted.conversation.operation = Some(operation);
    deleted
        .transition(
            AgentStatus::Stopped,
            NOW.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    deleted
        .transition(AgentStatus::Deleted, NOW.into(), None)
        .unwrap();
    deleted.validate_conversation().unwrap();
    let worktree = Worktree {
        id: deleted.worktree_id.clone(),
        workspace_id: deleted.workspace_id.clone(),
        sandbox_id: deleted.sandbox_id.clone(),
        owner: deleted.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/update/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "a".repeat(40),
        status: WorktreeStatus::Removed,
        agent_id: Some(deleted.id.clone()),
        revision: 5,
    };
    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: uuid::Uuid::new_v4().to_string(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: deleted.conversation.conversation_id.clone().unwrap(),
        runtime_generation: 1,
        active_turn: Some(98),
        after_seq: 120,
        assembly: AgentMessageAssembly {
            content: "x".repeat(66),
            ..Default::default()
        },
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
        output: Some(layer3_adapter::RuntimeOutputSource {
            native_conversation_id: deleted.conversation.conversation_id.clone().unwrap(),
            stream_id: uuid::Uuid::new_v4().to_string(),
            cursor: 673,
            payload_sha256: "b".repeat(64),
        }),
    };
    checkpoint.validate().unwrap();
    let history = vec![log(deleted.id.as_str(), 120, NOW)];
    {
        let mut state = store.lock();
        state.agents.insert(deleted.id.clone(), deleted.clone());
        state
            .worktrees
            .insert(worktree.id.clone(), worktree.clone());
        state.agent_logs.insert(deleted.id.clone(), history.clone());
        state
            .agent_message_checkpoints
            .insert(deleted.id.clone(), checkpoint.clone());
    }
    let target = image('b');
    let mut reviving = sandbox.clone();
    let mut revive = successor(&reviving, MajorOpKind::ReviveSandbox);
    let now_ms = crate::sandbox::store::memory::transactions::store_clock_ms().unwrap();
    revive.lease_until_ms = now_ms + 60_000;
    revive.deadline_at_ms = now_ms + 480_000;
    reviving
        .begin_revive_with_followup_update(target.clone(), NOW.into(), revive.clone())
        .unwrap();
    assert_eq!(reviving.pending_followup_update(), Some(target.as_str()));
    assert!(reviving.admitted_runtime_update_target().is_none());
    assert_eq!(reviving.retained_runtime_binding(), Some(&original_binding));
    assert_eq!(reviving.lifecycle.home, sandbox.lifecycle.home);
    assert!(runtime_update_agents_are_idle(std::slice::from_ref(
        &deleted
    )));
    store
        .save_sandbox(sandbox.revision, reviving.clone())
        .await
        .unwrap();

    let mut reserved = reviving.clone();
    let generation = reserved
        .reserve_lifecycle_runtime_generation(2, &revive.owner_member, revive.op_fence, NOW.into())
        .unwrap();
    assert_eq!(reserved.in_flight_operation(), Some(&revive));
    assert_eq!(reserved.retained_runtime_binding(), Some(&original_binding));
    store
        .save_sandbox(reviving.revision, reserved.clone())
        .await
        .unwrap();
    let rebound = crate::sandbox::RuntimeBinding {
        boot_id: Some("c".repeat(32)),
        provision_generation: Some(generation),
        bound_at: NOW.into(),
        ..original_binding.clone()
    };
    let mut active = reserved.clone();
    let mut wrong_image = rebound.clone();
    wrong_image.runtime_version = target.clone();
    assert!(active
        .publish_same_image_revival(&revive, wrong_image, NOW.into())
        .is_err());
    assert_eq!(active, reserved);
    active
        .publish_same_image_revival(&revive, rebound.clone(), NOW.into())
        .unwrap();
    assert_eq!(active.runtime.as_ref(), Some(&rebound));
    publish(
        &store,
        &reserved,
        active.clone(),
        Some(SandboxEventKind::Revived),
    )
    .await;

    let active_revision = active.revision;
    assert!(active
        .request_runtime_update(target.clone(), false, NOW.into())
        .unwrap());
    store
        .save_sandbox(active_revision, active.clone())
        .await
        .unwrap();
    let mut updating = active.clone();
    let update = successor(&updating, MajorOpKind::UpdateSandboxImage);
    updating
        .begin_image_rotation(target.clone(), NOW.into(), update.clone())
        .unwrap();
    assert_eq!(updating.in_flight_operation(), Some(&update));
    assert_eq!(update.phase, OpExecPhase::Executing);
    assert_ne!(update.op_id, revive.op_id);
    assert!(update.op_fence > revive.op_fence);
    assert_eq!(
        updating.admitted_runtime_update_target(),
        Some(target.as_str())
    );
    assert!(updating.pending_followup_update().is_none());
    assert_eq!(
        updating.lifecycle.rollback_image.as_deref(),
        Some(original_binding.runtime_version.as_str())
    );
    store
        .save_sandbox(active.revision, updating.clone())
        .await
        .unwrap();

    let mut updated = updating.clone();
    provision(&mut updated);
    let request = updated
        .lifecycle
        .runtime_update
        .as_mut()
        .unwrap()
        .request
        .as_mut()
        .unwrap();
    assert!(!request.automatic);
    request.completed_at = Some(NOW.into());
    updated.lifecycle.rollback_image = None;
    updated.lifecycle.cancel_operation();
    updated
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    publish(
        &store,
        &updating,
        updated.clone(),
        Some(SandboxEventKind::Rotated {
            runtime_version: target.clone(),
        }),
    )
    .await;

    let mut pausing = updated.clone();
    let admitted_at = i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
    let pause = ActiveOpLease::successor(
        pausing.operation_lease(),
        "pause-after-update".into(),
        MajorOpKind::PauseSandbox,
        "update-worker".into(),
        admitted_at,
    )
    .unwrap();
    pausing
        .begin_pause(
            NOW.into(),
            sandbox.lifecycle.paused_notice.clone(),
            pause.clone(),
        )
        .unwrap();
    store
        .save_sandbox(updated.revision, pausing.clone())
        .await
        .unwrap();
    let mut paused = pausing.clone();
    paused
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, NOW.into())
        .unwrap();
    publish(&store, &pausing, paused, None).await;

    let next = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(next.status, SandboxStatus::Paused);
    assert_eq!(next.lifecycle.home, sandbox.lifecycle.home);
    assert_eq!(
        next.lifecycle.paused_notice,
        sandbox.lifecycle.paused_notice
    );
    assert_eq!(
        next.retained_runtime_binding().unwrap().runtime_version,
        target
    );
    assert!(next
        .runtime_update_request()
        .unwrap()
        .completed_at
        .is_some());
    assert_eq!(
        store.get_agent(&deleted.id).await.unwrap(),
        Some(deleted.clone())
    );
    assert_eq!(
        store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    let state = store.lock();
    assert_eq!(
        state.agent_message_checkpoints.get(&deleted.id),
        Some(&checkpoint)
    );
    assert_eq!(state.agent_logs.get(&deleted.id), Some(&history));
}

async fn publish(
    store: &InMemorySandboxStore,
    current: &Sandbox,
    next: Sandbox,
    event: Option<SandboxEventKind>,
) {
    let mut readback: Sandbox =
        serde_json::from_slice(&serde_json::to_vec(&next).unwrap()).unwrap();
    readback.hydrate_operation_lease(next.operation_lease().cloned());
    readback
        .hydrate_pending_followup_update(next.pending_followup_update().map(str::to_owned))
        .unwrap();
    assert_eq!(readback, next);

    let agent_scope = if next.status == SandboxStatus::Active {
        SandboxLifecycleAgentScope::AllLive
    } else {
        SandboxLifecycleAgentScope::Touched
    };
    let events = std::iter::once(SandboxEventKind::StatusChanged {
        from: current.status,
        to: next.status,
    })
    .chain(event)
    .collect();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox: readback,
        agents: vec![],
        agent_scope,
        appended_at: NOW.into(),
        events,
    };
    let mut stale = mutation.clone();
    stale.guard.op_lease.as_mut().unwrap().op_fence += 1;
    assert_eq!(
        store.commit_sandbox_lifecycle(stale).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap().as_ref(),
        Some(current)
    );
    store.commit_sandbox_lifecycle(mutation).await.unwrap();
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(next));
}
