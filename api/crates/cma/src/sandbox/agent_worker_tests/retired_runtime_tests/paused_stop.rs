use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{SandboxCheckpointConversation, SandboxCheckpointRef};
use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
use sha2::{Digest, Sha256};

async fn retire_paused_parent(harness: &Harness, ready: &Agent, remove_runtime: bool) {
    retire_paused_parent_with_pending_stop(harness, ready, remove_runtime, None).await;
}

pub(super) async fn retire_paused_parent_with_pending_stop(
    harness: &Harness,
    ready: &Agent,
    remove_runtime: bool,
    reason: Option<AgentStopReason>,
) {
    let stamp = rfc3339_at(harness.now + Duration::from_secs(5));
    let mut paused = ready.clone();
    paused
        .transition(AgentStatus::Paused, stamp.clone(), None)
        .unwrap();
    harness
        .store
        .save_agent(ready.revision, paused)
        .await
        .unwrap();
    if let Some(reason) = reason {
        let paused = harness.stored(&ready.id).await;
        harness
            .store
            .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
                target: AgentControlTarget::from(&paused),
                reason,
                requested_at: stamp.clone(),
            })
            .await
            .unwrap();
    }
    if remove_runtime {
        harness.adapter.teardown(&harness.runtime).await.unwrap();
    }
    let mut sandbox = harness
        .store
        .get_sandbox(&ready.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    let archive = b"retained conversation".to_vec();
    let conversation_id = ready.conversation.conversation_id.clone().unwrap();
    let conversation = SandboxCheckpointConversation::new(
        ready.id.clone(),
        conversation_id.clone(),
        ConversationSnapshot {
            conversation_id,
            archive_sha256: format!("{:x}", Sha256::digest(&archive)),
            archive,
        },
    )
    .unwrap();
    sandbox.lifecycle.checkpoints.latest = Some(
        SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch: 1,
                object_reference: "checkpoint/paused".into(),
                sha256: "a".repeat(64),
                writers: WriterState::Resumed,
            },
            &[conversation],
            stamp.clone(),
        )
        .unwrap(),
    );
    sandbox.runtime = None;
    sandbox.status = SandboxStatus::Paused;
    sandbox.begin_retirement(stamp).unwrap();
    harness.store.save_sandbox(revision, sandbox).await.unwrap();
}

#[tokio::test]
async fn owner_stop_before_retirement_survives_worker_restart_and_preserves_original_reason() {
    use layer2_core::sandbox::store::{AgentControlStoreError, AgentStopRequest};

    let harness = Harness::with_generation(Arc::new(EmptyAgentSkillResolver), 4).await;
    let admitted = harness.admit("pending-owner-stop", Vec::new()).await;
    let ready = harness.drive_ready(&admitted.id).await;
    retire_paused_parent_with_pending_stop(&harness, &ready, true, Some(AgentStopReason::Owner))
        .await;
    let now = harness.now + Duration::from_secs(6);
    let pending = harness.stored(&ready.id).await;
    let request = AgentStopRequest {
        target: AgentControlTarget::from(&pending),
        reason: AgentStopReason::SandboxRetired,
        requested_at: rfc3339_at(now),
    };
    for _ in 0..2 {
        assert!(matches!(
            harness.store.schedule_agent_stop(request.clone()).await,
            Err(AgentControlStoreError::StopReasonConflict)
        ));
        assert_eq!(
            harness.stored(&ready.id).await.requested_stop_reason,
            Some(AgentStopReason::Owner)
        );
    }
    let original_stop = stop_lease(&pending).clone();
    let before = harness.backend.requests().await.len();
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), registry),
        },
        AgentWorkerConfig::new("replacement-worker", DEPLOYMENT_ID),
    );
    assert!(worker.run_one(&ready.id, now).await.unwrap());
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert!(stopped.operation_lease().is_none());
    assert!(stopped.operation_fence() >= original_stop.op_fence);
    assert_eq!(stopped.work.original_open, ready.work.original_open);
    assert_eq!(harness.backend.requests().await.len(), before);
    assert!(harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());
    let terminal_request = AgentStopRequest {
        target: AgentControlTarget::from(&stopped),
        ..request
    };
    assert!(matches!(
        harness.store.schedule_agent_stop(terminal_request).await,
        Err(AgentControlStoreError::StatusConflict {
            status: AgentStatus::Stopped,
        })
    ));
    assert_eq!(harness.stored(&ready.id).await.revision, stopped.revision);
}

#[tokio::test]
async fn retirement_after_pause_stops_agent_without_adopting_or_recreating_runtime() {
    let harness = Harness::with_generation(Arc::new(EmptyAgentSkillResolver), 4).await;
    let admitted = harness.admit("paused-retirement", Vec::new()).await;
    let ready = harness.drive_ready(&admitted.id).await;
    retire_paused_parent(&harness, &ready, true).await;
    let paused = harness.stored(&ready.id).await;
    let original_open = paused.work.original_open.clone();
    let before_requests = harness.backend.requests().await.len();
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&paused),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(harness.now + Duration::from_secs(6)),
        })
        .await
        .unwrap();
    assert!(harness
        .worker
        .run_one(&ready.id, harness.now + Duration::from_secs(6))
        .await
        .unwrap());
    let stopped = harness.stored(&ready.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert!(stopped.operation_lease().is_none());
    assert_eq!(stopped.work.original_open, original_open);
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        stopped.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    assert_eq!(harness.backend.requests().await.len(), before_requests);
    assert!(harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());
    assert!(harness.registry.resolve(&Harness::target(&ready)).is_none());
    let logs = harness.store.agent_log(&ready.id, 0, 40).await.unwrap();
    assert!(
        matches!(logs.last().map(|entry| &entry.kind), Some(AgentLogKind::Stopped { reason }) if reason == "sandbox_retired")
    );
}

#[tokio::test]
async fn retiring_agent_without_checkpoint_provenance_keeps_cleanup_pending() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("unproven-retirement", Vec::new()).await;
    let ready = harness.drive_ready(&admitted.id).await;
    retire_paused_parent(&harness, &ready, true).await;
    let mut sandbox = harness
        .store
        .get_sandbox(&ready.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.lifecycle.checkpoints.latest = None;
    sandbox.revision += 1;
    harness.store.save_sandbox(revision, sandbox).await.unwrap();
    let paused = harness.stored(&ready.id).await;
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&paused),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(harness.now + Duration::from_secs(6)),
        })
        .await
        .unwrap();
    let admitted = harness.stored(&ready.id).await;
    let original_stop = stop_lease(&admitted).clone();
    assert!(harness
        .worker
        .run_one(&ready.id, harness.now + Duration::from_secs(6))
        .await
        .unwrap());
    let pending = harness.stored(&ready.id).await;
    let retry = stop_lease(&pending);
    assert_eq!(retry.op_id, original_stop.op_id);
    assert_eq!(retry.originating_fence(), original_stop.originating_fence());
    assert_eq!(pending.work.attempts, admitted.work.attempts + 1);
    assert_eq!(pending.work.original_open, ready.work.original_open);
    assert!(pending.stopped_at.is_none());
}

#[tokio::test]
async fn retiring_agent_does_not_treat_a_missing_binding_as_provider_runtime_absence() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("runtime-still-present", Vec::new()).await;
    let ready = harness.drive_ready(&admitted.id).await;
    retire_paused_parent(&harness, &ready, false).await;
    let paused = harness.stored(&ready.id).await;
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&paused),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(harness.now + Duration::from_secs(6)),
        })
        .await
        .unwrap();
    let admitted = harness.stored(&ready.id).await;
    let original_stop = stop_lease(&admitted).clone();
    assert!(harness
        .worker
        .run_one(&ready.id, harness.now + Duration::from_secs(6))
        .await
        .unwrap());
    let pending = harness.stored(&ready.id).await;
    let retry = stop_lease(&pending);
    assert_eq!(retry.op_id, original_stop.op_id);
    assert_eq!(retry.originating_fence(), original_stop.originating_fence());
    assert_eq!(pending.work.attempts, admitted.work.attempts + 1);
    assert_eq!(pending.work.original_open, ready.work.original_open);
    assert!(pending.stopped_at.is_none());
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap().len(), 1);
}

pub(super) fn stop_lease(agent: &Agent) -> &ActiveOpLease {
    assert_eq!(agent.status, AgentStatus::Stopping);
    let lease = agent.operation_lease().expect("admitted Stop custody");
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(lease.op_fence > 0);
    lease
}
