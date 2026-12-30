use std::sync::Arc;

use layer3_adapter::{ConversationUpdate, SessionUpdate};

use super::super::{
    AgentLogStore, AgentStore, PageRequest, SandboxEventStore, SandboxLifecycleAgentMutation,
    SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxMutationGuard, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
    SandboxRuntimeLossRequest, SandboxStore, SandboxStoreError,
};
use super::InMemorySandboxStore;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::{
    agent, checkpoint, retained_launch_home, sandbox, IDLE_AT, NOW,
};
use crate::sandbox::*;
use crate::{AgentId, SandboxId, SubjectId};

#[path = "interruption_tests.rs"]
mod interruption_tests;
#[path = "retirement_loss_tests.rs"]
mod retirement_loss_tests;
#[path = "reconciliation_test_support.rs"]
mod support;
use support::loss_request;

#[tokio::test]
async fn authority_scan_includes_every_state_owner_and_bound_runtime_in_stable_order() {
    let store = InMemorySandboxStore::default();
    let statuses = [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ];
    for (index, status) in statuses.into_iter().enumerate().rev() {
        let mut value = sandbox();
        value.id = SandboxId(format!("sbx_{index:02}"));
        value.owner = SubjectId(format!("owner-{index}"));
        value.name = value.id.to_string();
        value.lifecycle.checkpoints.latest = Some(checkpoint(1, IDLE_AT));
        if matches!(
            status,
            SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating
        ) {
            value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
            value.lifecycle.runtime_generation_high_water = 1;
            value.runtime.as_mut().unwrap().provision_generation = Some(1);
        }
        match status {
            SandboxStatus::Pausing => {
                let lease = operation(&value, MajorOpKind::PauseSandbox);
                value.begin_pause(NOW.into(), None, lease).unwrap();
            }
            SandboxStatus::Reviving => {
                value.status = SandboxStatus::Paused;
                value.runtime = None;
                let lease = operation(&value, MajorOpKind::ReviveSandbox);
                value.begin_revive(NOW.into(), lease).unwrap();
            }
            SandboxStatus::Rotating => {
                queue_fixture_image_update(&mut value);
                let lease = operation(&value, MajorOpKind::UpdateSandboxImage);
                value
                    .begin_image_rotation("image-v2".into(), NOW.into(), lease)
                    .unwrap();
            }
            SandboxStatus::Provisioning | SandboxStatus::Retiring => {
                value.status = status;
                let kind = if status == SandboxStatus::Provisioning {
                    MajorOpKind::ProvisionSandbox
                } else {
                    MajorOpKind::RetireSandbox
                };
                value.hydrate_operation_lease(Some(operation(&value, kind)));
            }
            _ => value.status = status,
        }
        if status == SandboxStatus::Paused {
            value.runtime = None;
        }
        if status == SandboxStatus::Failed {
            value.failure = Some(TypedFailure {
                class: "runtime_lost".into(),
                detail: "gone".into(),
            });
        }
        if status == SandboxStatus::Retired {
            value.retired_at = Some(NOW.into());
        }
        value.validate().unwrap();
        store.lock().domain.sandboxes.insert(value.id.clone(), value);
    }
    let mut cursor = None;
    let mut found = Vec::new();
    loop {
        let page = store
            .sandbox_runtime_authority(&PageRequest::new(3, cursor).unwrap())
            .await
            .unwrap();
        found.extend(page.items);
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        found
            .iter()
            .map(|sandbox| sandbox.status)
            .collect::<Vec<_>>(),
        statuses
    );
    assert_eq!(
        found
            .iter()
            .map(|sandbox| sandbox.id.as_str())
            .collect::<Vec<_>>(),
        (0..statuses.len())
            .map(|index| format!("sbx_{index:02}"))
            .collect::<Vec<_>>()
    );
    assert!(found
        .iter()
        .find(|sandbox| sandbox.status == SandboxStatus::Retired)
        .unwrap()
        .runtime
        .is_some());
    assert_eq!(
        store
            .sandbox_runtime_authority(&PageRequest {
                limit: 0,
                cursor: None
            })
            .await,
        Err(SandboxStoreError::InvalidPage)
    );
}

#[tokio::test]
async fn active_loss_fences_every_agent_and_preserves_checkpoint_lineage_and_owner_logs() {
    let mut live = agent("agt_a", "conversation-a", 4);
    live.status = AgentStatus::WaitingApproval;
    live.conversation.active_turn = Some(2);
    live.conversation.operation = Some(
        AgentOperationRecord::new(
            1,
            4,
            2,
            AgentOperationIntent::send_message("owner work"),
            IDLE_AT.into(),
        )
        .unwrap(),
    );
    live.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "old-turn".into(),
            MajorOpKind::Turn,
            "old-worker".into(),
            i64::try_from(crate::seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1000,
        )
        .unwrap(),
    ));
    let mut attempted = QueuedAgentMessage::new(1, "owner work".into(), IDLE_AT.into()).unwrap();
    attempted.fence_dispatch(IDLE_AT.into()).unwrap();
    live.conversation.queued_messages = vec![
        attempted,
        QueuedAgentMessage::new(4, "never attempted".into(), NOW.into()).unwrap(),
    ];
    let mut newer = agent("agt_new", "conversation-new", 1);
    newer.status = AgentStatus::Starting;
    newer.ready_at = None;
    newer.conversation.conversation_id = None;
    newer.conversation.runtime_generation = None;
    newer.conversation.first_message =
        Some(FirstMessageRecord::new("launch-new", "first work", NOW).unwrap());
    let (store, original) = fixture(vec![live.clone(), newer.clone()], true);
    let before_logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    let request = loss_request(&original);
    assert_eq!(
        store.recover_runtime_loss(request.clone()).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let recovered = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(recovered.status, SandboxStatus::Reviving);
    assert_eq!(recovered.runtime, None);
    assert_eq!(
        recovered.lifecycle.checkpoints,
        original.lifecycle.checkpoints
    );
    assert_eq!(recovered.profile, original.profile);
    assert_eq!(recovered.credential, original.credential);
    let recovery = recovered.in_flight_operation().unwrap();
    assert_eq!(recovery.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(recovery.phase, OpExecPhase::Executing);
    let source = recovered.retained_home_recovery().unwrap();
    assert_eq!(source.source_generation, 4);
    assert_eq!(
        source.home_identity,
        original
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap()
    );
    assert!(recovered.lifecycle.paused_notice.is_some());
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(parked.conversation.runtime_generation, Some(5));
    assert_eq!(
        parked.conversation.conversation_id,
        live.conversation.conversation_id
    );
    assert_eq!(parked.conversation.active_turn, None);
    assert!(parked.work.is_settled());
    assert_ne!(parked.operation_lease(), live.operation_lease());
    assert!(parked.operation_fence() >= live.operation_fence());
    let operation = parked.conversation.operation.as_ref().unwrap();
    assert_eq!(operation.state, AgentOperationDelivery::RuntimeLost);
    assert_eq!(operation.write_confirmed_at, None);
    assert_eq!(operation.execution_observed_at, None);
    assert!(!operation.blocks_dispatch());
    assert_eq!(parked.conversation.queued_messages.len(), 1);
    assert_eq!(
        parked.conversation.queued_messages[0].content,
        "never attempted"
    );
    assert_eq!(
        parked.conversation.queued_messages[0].state,
        QueuedMessageState::Queued
    );
    let logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    assert_eq!(&logs[..before_logs.len()], &before_logs);
    assert!(logs
        .iter()
        .any(|entry| entry.kind == AgentLogKind::TurnInterrupted { turn_sequence: 2 }));
    assert!(logs.iter().any(|entry| matches!(
        entry.kind,
        AgentLogKind::OperationDeliveryChanged {
            state: AgentOperationDelivery::RuntimeLost,
            ..
        }
    )));
    assert_eq!(parked.conversation.last_seq, logs.last().unwrap().seq);
    let starting = store.get_agent(&newer.id).await.unwrap().unwrap();
    assert_eq!(starting.status, AgentStatus::Starting);
    assert_eq!(starting.stop_reason, None);
    assert_eq!(starting.revision, newer.revision + 1);
    assert!(starting.work.lease.is_none());
    assert!(!recovered.restores_agent(&starting));
    let first = starting.conversation.first_message.as_ref().unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Queued);
    assert_eq!(first.dispatch_fenced_at, None);
    assert_eq!(first.write_confirmed_at, None);
    assert_eq!(first.text, "first work");
    first.validate().unwrap();
    let events = store.sandbox_events(&original.id, 0, 100).await.unwrap();
    assert_eq!(
        store.recover_runtime_loss(request).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        store.sandbox_events(&original.id, 0, 100).await.unwrap(),
        events
    );
    assert_eq!(store.agent_log(&live.id, 0, 100).await.unwrap(), logs);
}

#[tokio::test]
async fn loss_without_checkpoint_fails_once_and_stops_every_live_agent() {
    let live = agent("agt_a", "conversation-a", 1);
    let (store, original) = fixture(vec![live.clone()], false);
    assert_eq!(
        store
            .recover_runtime_loss(loss_request(&original))
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::Failed
    );
    let failed = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "runtime_lost");
    assert_eq!(failed.runtime, None);
    assert!(failed.in_flight_operation().is_none());
    assert_eq!(
        store.get_agent(&live.id).await.unwrap().unwrap().status,
        AgentStatus::Stopped
    );
    assert!(store.sandbox_events(&original.id, 0, 100).await.unwrap().iter().any(|event|
        matches!(&event.kind, SandboxEventKind::Failed { failure } if failure.class == "runtime_lost")));
}

#[tokio::test]
async fn recovery_preserves_unattempted_first_message_on_a_checkpoint_covered_agent() {
    let mut live = agent("agt_a", "conversation-a", 1);
    live.conversation.first_message =
        Some(FirstMessageRecord::new("launch", "first work", NOW).unwrap());
    let (store, original) = fixture(vec![live.clone()], true);
    store
        .recover_runtime_loss(loss_request(&original))
        .await
        .unwrap();
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert_eq!(
        parked.conversation.first_message,
        live.conversation.first_message
    );
    assert!(parked.work.is_settled());
}

#[tokio::test]
async fn covered_queued_first_message_reopen_preserves_exact_durable_owner_input() {
    let mut live = agent("agt_a", "conversation-a", 1);
    live.conversation.first_message =
        Some(FirstMessageRecord::new("launch", "first work", NOW).unwrap());
    let (store, original) = fixture(vec![live.clone()], true);
    let mut request = loss_request(&original);
    request.retain_runtime = true;
    store.recover_runtime_loss(request).await.unwrap();
    let mut current = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let lease = current.in_flight_operation().unwrap().clone();
    let generation = current
        .reserve_lifecycle_runtime_generation(6, &lease.owner_member, lease.op_fence, NOW.into())
        .unwrap();
    let binding = crate::sandbox::RuntimeBinding {
        provision_generation: Some(generation),
        boot_id: Some("b".repeat(32)),
        bound_at: NOW.into(),
        ..original.runtime.unwrap()
    };
    store
        .lock()
        .domain
        .sandboxes
        .insert(current.id.clone(), current.clone());
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    let mut reopened = parked.clone();
    reopened.conversation.runtime_generation = Some(6);
    reopened
        .transition(AgentStatus::Ready, NOW.into(), None)
        .unwrap();
    reopened.conversation.last_seq += 2;
    let mut next = current.clone();
    next.publish_same_image_revival(&lease, binding, NOW.into())
        .unwrap();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&current),
        sandbox: next,
        agents: vec![SandboxLifecycleAgentMutation {
            expected_revision: parked.revision,
            agent: reopened,
            logs: vec![
                AgentLogKind::ConversationOpened {
                    conversation_id: "conversation-a".into(),
                    runtime_generation: 6,
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
            ],
        }],
        agent_scope: SandboxLifecycleAgentScope::AllLive,
        appended_at: NOW.into(),
        events: vec![
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active,
            },
            SandboxEventKind::Revived,
            SandboxEventKind::AgentStatusChanged {
                agent_id: live.id.clone(),
                from: AgentStatus::Paused,
                to: AgentStatus::Ready,
            },
        ],
    };
    let mut forged = mutation.clone();
    forged.agents[0].agent.conversation.first_message = None;
    assert!(store.commit_sandbox_lifecycle(forged).await.is_err());
    assert_eq!(
        store.get_agent(&live.id).await.unwrap(),
        Some(parked.clone())
    );
    store.commit_sandbox_lifecycle(mutation).await.unwrap();
    let ready = store.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work, parked.work);
    assert!(ready
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|first| first.state == FirstMessageDelivery::Queued));
    assert_eq!(
        ready.conversation.first_message,
        live.conversation.first_message
    );
}

#[tokio::test]
async fn recovery_parks_two_captured_conversations_and_leaves_terminal_history_unchanged() {
    use layer3_adapter::{CheckpointReceipt, ConversationSnapshot, WriterState};
    use sha2::{Digest, Sha256};
    let first = agent("agt_a", "conversation-a", 1);
    let second = agent("agt_b", "conversation-b", 1);
    let mut terminal = agent("agt_c", "conversation-c", 1);
    terminal
        .transition(
            AgentStatus::Stopped,
            IDLE_AT.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    let agents = vec![first.clone(), second.clone(), terminal.clone()];
    let (store, mut original) = fixture(agents.clone(), true);
    let captures = agents
        .iter()
        .map(|agent| {
            let conversation_id = agent.conversation.conversation_id.clone().unwrap();
            let archive = conversation_id.as_bytes().to_vec();
            SandboxCheckpointConversation::new(
                agent.id.clone(),
                &conversation_id,
                ConversationSnapshot {
                    conversation_id: conversation_id.clone(),
                    archive_sha256: format!("{:x}", Sha256::digest(&archive)),
                    archive,
                },
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    original.lifecycle.checkpoints.latest = Some(
        SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch: 1,
                object_reference: "checkpoint-all".into(),
                sha256: "a".repeat(64),
                writers: WriterState::Resumed,
            },
            &captures,
            IDLE_AT,
        )
        .unwrap(),
    );
    store
        .lock()
        .domain
        .sandboxes
        .insert(original.id.clone(), original.clone());
    store
        .recover_runtime_loss(loss_request(&original))
        .await
        .unwrap();
    for before in [first, second] {
        let after = store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(after.status, AgentStatus::Paused);
        assert_eq!(
            after.conversation.conversation_id,
            before.conversation.conversation_id
        );
        assert_eq!(after.worktree_id, before.worktree_id);
        assert_eq!(after.workspace_id, before.workspace_id);
        assert_eq!(after.title, before.title);
        assert_eq!(after.capabilities, before.capabilities);
    }
    assert_eq!(store.get_agent(&terminal.id).await.unwrap(), Some(terminal));
}

#[tokio::test]
async fn recovery_fails_attempted_first_message_without_inventing_write_confirmation() {
    for confirmed in [false, true] {
        let mut live = agent("agt_a", "conversation-a", 3);
        let mut first = FirstMessageRecord::new("launch", "first work", IDLE_AT).unwrap();
        first.fence_dispatch(2, 1, IDLE_AT.into()).unwrap();
        if confirmed {
            first.mark_write_confirmed(IDLE_AT.into()).unwrap();
        }
        live.status = AgentStatus::Working;
        live.conversation.active_turn = Some(2);
        live.conversation.first_message = Some(first.clone());
        let (store, original) = fixture(vec![live.clone()], true);
        store
            .recover_runtime_loss(loss_request(&original))
            .await
            .unwrap();
        let parked = store.get_agent(&live.id).await.unwrap().unwrap();
        let settled = parked.conversation.first_message.unwrap();
        assert_eq!(settled.state, FirstMessageDelivery::Failed);
        assert_eq!(settled.write_confirmed_at, first.write_confirmed_at);
        assert_eq!(settled.execution_observed_at, first.execution_observed_at);
        assert!(!settled.failure.as_ref().unwrap().retryable);
    }
}

#[tokio::test]
async fn lost_runtime_never_reopens_an_agent_with_prior_owner_stop_intent() {
    for retained_home in [true, false] {
        let mut live = agent("agt_a", "conversation-a", 1);
        live.request_stop(AgentStopReason::Owner, IDLE_AT.into())
            .unwrap();
        let (store, original) = fixture(vec![live.clone()], retained_home);
        store
            .recover_runtime_loss(loss_request(&original))
            .await
            .unwrap();
        let parent = store.get_sandbox(&original.id).await.unwrap().unwrap();
        let after = store.get_agent(&live.id).await.unwrap().unwrap();
        assert!(!parent.restores_agent(&after));
        if retained_home {
            assert_eq!(after.status, AgentStatus::Stopping);
            assert_eq!(after.requested_stop_reason, Some(AgentStopReason::Owner));
            assert_eq!(after.conversation.runtime_generation, Some(5));
            assert!(after.work.lease.is_none());
            assert_eq!(after.revision, live.revision + 1);
        } else {
            assert_eq!(after.status, AgentStatus::Stopped);
            assert_eq!(after.stop_reason, Some(AgentStopReason::Owner));
            assert_eq!(after.requested_stop_reason, None);
            assert!(after.work.is_settled());
        }
    }
}

#[tokio::test]
async fn replacement_loss_allocates_new_lifecycle_authority_and_preserves_rotation_target() {
    for kind in [MajorOpKind::ReviveSandbox, MajorOpKind::UpdateSandboxImage] {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let live = agent("agt_a", "conversation-a", 1);
            let (store, mut original) = fixture(vec![live], true);
            original.lifecycle.home_recovery = original.lifecycle.select_home_recovery().unwrap();
            let mut lease = if kind == MajorOpKind::UpdateSandboxImage {
                queue_fixture_image_update(&mut original);
                let lease = operation(&original, kind);
                original
                    .begin_image_rotation("image-v2".into(), IDLE_AT.into(), lease.clone())
                    .unwrap();
                lease
            } else {
                let lease = operation(&original, kind);
                let runtime = original.runtime.take();
                original.status = SandboxStatus::Paused;
                original
                    .begin_revive(IDLE_AT.into(), lease.clone())
                    .unwrap();
                original.runtime = runtime;
                lease
            };
            lease.phase = phase;
            original.hydrate_operation_lease(Some(lease.clone()));
            store
                .lock()
                .domain
                .sandboxes
                .insert(original.id.clone(), original.clone());
            assert_eq!(
                store
                    .recover_runtime_loss(loss_request(&original))
                    .await
                    .unwrap(),
                SandboxRuntimeLossOutcome::RecoveryScheduled
            );
            let next = store.get_sandbox(&original.id).await.unwrap().unwrap();
            let recovery = next.in_flight_operation().unwrap();
            assert!(recovery.op_fence > lease.op_fence);
            assert_eq!(recovery.op_id, lease.op_id);
            assert_eq!(recovery.originating_fence(), lease.originating_fence());
            assert_eq!(recovery.deadline_at_ms, lease.deadline_at_ms);
            assert_eq!(recovery.op_kind, kind);
            assert!(next.runtime.is_none());
            assert_eq!(
                next.retained_home_recovery().unwrap().home_identity,
                original.retained_home_recovery().unwrap().home_identity
            );
            if kind == MajorOpKind::UpdateSandboxImage {
                assert_eq!(
                    next.runtime_update_request().unwrap().target_version,
                    "image-v2"
                );
                assert_eq!(next.lifecycle.rollback_image.as_deref(), Some("image-v1"));
                assert_eq!(
                    next.lifecycle.rollback_image,
                    original.lifecycle.rollback_image
                );
            }
        }
    }
}

#[tokio::test]
async fn runtime_loss_mid_pause_preserves_the_durable_pause_intent() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        let live = agent("agt_a", "conversation-a", 1);
        let (store, mut original) = fixture(vec![live.clone()], true);
        let mut lease = operation(&original, MajorOpKind::PauseSandbox);
        original
            .begin_pause(IDLE_AT.into(), Some("idle notice".into()), lease.clone())
            .unwrap();
        lease.phase = phase;
        original.hydrate_operation_lease(Some(lease.clone()));
        store
            .lock()
            .domain
            .sandboxes
            .insert(original.id.clone(), original.clone());
        store
            .recover_runtime_loss(loss_request(&original))
            .await
            .unwrap();
        let next = store.get_sandbox(&original.id).await.unwrap().unwrap();
        assert_eq!(next.status, SandboxStatus::Reviving);
        let recovery = next.in_flight_operation().unwrap();
        assert_eq!(recovery.op_kind, MajorOpKind::ReviveSandbox);
        assert!(recovery.op_fence > lease.op_fence);
        assert_eq!(next.runtime, None);
        assert_eq!(
            next.retained_home_recovery()
                .unwrap()
                .resume_pause
                .as_ref()
                .unwrap()
                .notice
                .as_deref(),
            Some("idle notice")
        );
        assert_eq!(
            store.get_agent(&live.id).await.unwrap().unwrap().status,
            AgentStatus::Paused
        );
    }
}

#[tokio::test]
async fn stale_or_mismatched_runtime_observations_never_mutate_newer_authority() {
    let live = agent("agt_a", "conversation-a", 1);
    let (store, original) = fixture(vec![live.clone()], true);
    for mismatch in 0..4 {
        let mut request = loss_request(&original);
        match mismatch {
            0 => request.expected_revision += 1,
            1 => request.expected_runtime.as_mut().unwrap().runtime_id = "replacement".into(),
            2 => request.expected_runtime.as_mut().unwrap().runtime_version = "image-v2".into(),
            _ => request.expected_runtime.as_mut().unwrap().bound_at = NOW.into(),
        }
        assert_eq!(
            store.recover_runtime_loss(request).await.unwrap(),
            SandboxRuntimeLossOutcome::Superseded
        );
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(original.clone())
        );
        assert_eq!(store.get_agent(&live.id).await.unwrap(), Some(live.clone()));
    }
    assert!(store
        .sandbox_events(&original.id, 0, 100)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn delayed_pending_boundary_supersedes_newer_agent_progress_for_retained_home() {
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let live = agent("agt_a", "conversation-a", 1);
    let (store, mut original) = fixture(vec![live.clone()], true);
    original.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:runtime-old".into();
    original.lifecycle.runtime_generation_high_water = 1;
    original.runtime.as_mut().unwrap().provision_generation = Some(1);
    original.runtime.as_mut().unwrap().boot_id = Some("1".repeat(32));
    let mut home = SandboxHome::reserve(
        &original.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "empty".into(),
            template_generation: "seed".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "original-disk".into(),
        storage_generation: "disk-generation".into(),
    })
    .unwrap();
    original.lifecycle.home = Some(Box::new(home));
    let lease = operation(&original, MajorOpKind::PauseSandbox);
    original.begin_pause(NOW.into(), None, lease).unwrap();
    original.validate().unwrap();
    store
        .lock()
        .domain
        .sandboxes
        .insert(original.id.clone(), original.clone());

    // The provider's delayed Pending/absence snapshot was taken at IDLE_AT.
    // Agent progress committed after that boundary must make the CAS a race.
    let mut newer = store.get_agent(&live.id).await.unwrap().unwrap();
    newer.updated_at = NOW.into();
    newer.revision += 1;
    store.lock().domain.agents.insert(newer.id.clone(), newer.clone());
    let mut request = loss_request(&original);
    request.retain_runtime = true;
    request.observed_at = IDLE_AT.into();
    assert_eq!(
        store.recover_runtime_loss(request).await.unwrap(),
        SandboxRuntimeLossOutcome::NotEligible
    );
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(original)
    );
    assert_eq!(store.get_agent(&newer.id).await.unwrap(), Some(newer));
}

#[tokio::test]
async fn fresh_retained_home_loss_still_schedules_recovery_after_old_boundary() {
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let live = agent("agt_a", "conversation-a", 1);
    let (store, mut original) = fixture(vec![live], true);
    original.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:runtime-old".into();
    original.lifecycle.runtime_generation_high_water = 1;
    original.runtime.as_mut().unwrap().provision_generation = Some(1);
    original.runtime.as_mut().unwrap().boot_id = Some("1".repeat(32));
    let mut home = SandboxHome::reserve(
        &original.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "empty".into(),
            template_generation: "seed".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "original-disk".into(),
        storage_generation: "disk-generation".into(),
    })
    .unwrap();
    original.lifecycle.home = Some(Box::new(home));
    let lease = operation(&original, MajorOpKind::PauseSandbox);
    original.begin_pause(NOW.into(), None, lease).unwrap();
    original.validate().unwrap();
    store
        .lock()
        .domain
        .sandboxes
        .insert(original.id.clone(), original.clone());
    let mut request = loss_request(&original);
    request.retain_runtime = true;
    request.observed_at = NOW.into();
    assert_eq!(
        store.recover_runtime_loss(request).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let recovered = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(recovered.lifecycle.home, original.lifecycle.home);
    assert!(recovered.lifecycle.suspended_runtime.is_some());
}

#[tokio::test]
async fn unbound_recovery_steps_are_intentional_but_active_without_binding_is_lost() {
    for active in [false, true] {
        let (store, mut original) = fixture(vec![], true);
        original.runtime = None;
        if !active {
            original.status = SandboxStatus::Paused;
            let lease = operation(&original, MajorOpKind::ReviveSandbox);
            original.begin_revive(IDLE_AT.into(), lease).unwrap();
        }
        store
            .lock()
            .domain
            .sandboxes
            .insert(original.id.clone(), original.clone());
        assert_eq!(
            store
                .recover_runtime_loss(loss_request(&original))
                .await
                .unwrap(),
            if active {
                SandboxRuntimeLossOutcome::RecoveryScheduled
            } else {
                SandboxRuntimeLossOutcome::NotEligible
            }
        );
    }
}

#[tokio::test]
async fn concurrent_recovery_claims_commit_all_state_once() {
    let live = agent("agt_a", "conversation-a", 1);
    let (store, original) = fixture(vec![live.clone()], true);
    let store = Arc::new(store);
    let request = loss_request(&original);
    let (left, right) = tokio::join!(
        store.recover_runtime_loss(request.clone()),
        store.recover_runtime_loss(request)
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == SandboxRuntimeLossOutcome::RecoveryScheduled)
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == SandboxRuntimeLossOutcome::Superseded)
            .count(),
        1
    );
    assert_eq!(
        store
            .get_sandbox(&original.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        original.revision + 1
    );
    assert_eq!(
        store.get_agent(&live.id).await.unwrap().unwrap().revision,
        live.revision + 1
    );
}

#[tokio::test]
async fn corrupt_evidence_rolls_back_sandbox_all_agents_logs_and_events() {
    for corruption in 0..5 {
        let live = agent("agt_a", "conversation-a", 1);
        let second = agent("agt_b", "conversation-b", 1);
        let (store, original) = fixture(vec![live.clone(), second.clone()], true);
        {
            let mut state = store.lock();
            match corruption {
                0 => state.domain.agent_logs.get_mut(&second.id).unwrap()[0].seq = 2,
                1 => {
                    state
                        .domain
                        .agents
                        .get_mut(&second.id)
                        .unwrap()
                        .conversation
                        .last_seq = 2
                }
                2 => {
                    state.domain.agent_logs.get_mut(&second.id).unwrap()[0].agent_id =
                        AgentId("foreign".into())
                }
                3 => state
                    .domain
                    .sandbox_events
                    .entry(original.id.clone())
                    .or_default()
                    .push(SandboxEvent {
                        sandbox_id: original.id.clone(),
                        seq: 2,
                        appended_at: IDLE_AT.into(),
                        kind: SandboxEventKind::Created,
                    }),
                _ => state.domain.agents.get_mut(&second.id).unwrap().owner = SubjectId("foreign".into()),
            }
        }
        let before = store.lock().clone();
        assert!(store
            .recover_runtime_loss(loss_request(&original))
            .await
            .is_err());
        let after = store.lock().clone();
        assert_eq!(after.domain.sandboxes, before.domain.sandboxes);
        assert_eq!(after.domain.agents, before.domain.agents);
        assert_eq!(after.domain.agent_logs, before.domain.agent_logs);
        assert_eq!(after.domain.sandbox_events, before.domain.sandbox_events);
    }
}

#[tokio::test]
async fn retired_runtime_generation_rejects_delayed_stream_updates_before_reopen() {
    let live = agent("agt_a", "conversation-a", 1);
    let (store, original) = fixture(vec![live.clone()], true);
    let store = Arc::new(store);
    store
        .recover_runtime_loss(loss_request(&original))
        .await
        .unwrap();
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let mut assembly = AgentMessageAssembly::default();
    let before = store.agent_log(&live.id, 0, 100).await.unwrap();
    let result = recorder
        .record_update(
            &live.id,
            4,
            &mut assembly,
            &ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                layer3_adapter::ContentChunk::new(layer3_adapter::ContentBlock::from(
                    "late output",
                )),
            )),
            NOW.into(),
        )
        .await;
    assert_eq!(result, Err(AgentConversationError::StaleGeneration));
    assert_eq!(store.agent_log(&live.id, 0, 100).await.unwrap(), before);
}

#[tokio::test]
async fn runtime_loss_keeps_public_transcript_and_usage_readable_before_reopen() {
    use crate::sandbox::agent_reads_fold::fold_agent_log;
    let mut live = agent("agt_a", "conversation-a", 6);
    live.status = AgentStatus::Working;
    live.conversation.active_turn = Some(3);
    let (store, original) = fixture(vec![live.clone()], true);
    let kinds = vec![
        AgentLogKind::Created {
            workspace_id: live.workspace_id.clone(),
            worktree_id: live.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation-a".into(),
            runtime_generation: 4,
        },
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: 3,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "Keep my work visible".into(),
        },
        AgentLogKind::AgentMessage {
            content: "The completed portion".into(),
        },
        AgentLogKind::Usage {
            input_tokens: 12,
            output_tokens: 5,
            context_used: 7,
            context_window: None,
        },
    ];
    let logs = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| AgentLogEntry {
            agent_id: live.id.clone(),
            seq: u64::try_from(index).unwrap() + 1,
            appended_at: IDLE_AT.into(),
            kind,
        })
        .collect::<Vec<_>>();
    let before = fold_agent_log(&live, &logs).unwrap();
    store.lock().domain.agent_logs.insert(live.id.clone(), logs);
    store
        .recover_runtime_loss(loss_request(&original))
        .await
        .unwrap();
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    let mut logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    let after = fold_agent_log(&parked, &logs).unwrap();
    assert_eq!(after.usage.usage, before.usage.usage);
    assert_eq!(
        after.transcript.turns[0].owner_message,
        "Keep my work visible"
    );
    assert_eq!(
        after.transcript.turns[0].agent_messages,
        vec!["The completed portion"]
    );
    assert!(matches!(
        after.transcript.turns[0].outcome,
        AgentTurnOutcome::Interrupted { .. }
    ));
    let marker = logs
        .iter_mut()
        .find(|entry| matches!(entry.kind, AgentLogKind::RuntimeGenerationRetired { .. }))
        .unwrap();
    marker.kind = AgentLogKind::RuntimeGenerationRetired {
        previous_generation: 3,
        runtime_generation: 5,
    };
    assert!(fold_agent_log(&parked, &logs).is_err());
}

#[tokio::test]
async fn unmatched_agent_keeps_never_attempted_owner_input_readable_without_scheduling_it() {
    use crate::sandbox::agent_reads_fold::fold_agent_log;
    let mut live = agent("agt_a", "conversation-a", 3);
    live.conversation.queued_messages =
        vec![QueuedAgentMessage::new(3, "Queued owner work".into(), IDLE_AT.into()).unwrap()];
    let (store, original) = fixture(vec![live.clone()], false);
    let kinds = vec![
        AgentLogKind::Created {
            workspace_id: live.workspace_id.clone(),
            worktree_id: live.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation-a".into(),
            runtime_generation: 4,
        },
        AgentLogKind::OwnerMessage {
            content: "Queued owner work".into(),
        },
    ];
    let logs = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| AgentLogEntry {
            agent_id: live.id.clone(),
            seq: u64::try_from(index).unwrap() + 1,
            appended_at: IDLE_AT.into(),
            kind,
        })
        .collect::<Vec<_>>();
    store.lock().domain.agent_logs.insert(live.id.clone(), logs);
    store
        .recover_runtime_loss(loss_request(&original))
        .await
        .unwrap();
    let stopped = store.get_agent(&live.id).await.unwrap().unwrap();
    let logs = store.agent_log(&live.id, 0, 100).await.unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(stopped.work.is_settled());
    assert_eq!(
        stopped.conversation.queued_messages,
        live.conversation.queued_messages
    );
    fold_agent_log(&stopped, &logs).unwrap();
}

fn fixture(agents: Vec<Agent>, with_checkpoint: bool) -> (InMemorySandboxStore, Sandbox) {
    let store = InMemorySandboxStore::default();
    let mut value = sandbox();
    if with_checkpoint {
        value.lifecycle.checkpoints.latest = Some(checkpoint(1, IDLE_AT));
        value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
        value.lifecycle.runtime_generation_high_water = 4;
        let binding = value.runtime.as_mut().unwrap();
        binding.provision_generation = Some(4);
        binding.boot_id = Some("a".repeat(32));
    }
    {
        let mut state = store.lock();
        state.domain.sandboxes.insert(value.id.clone(), value.clone());
        for agent in agents {
            let logs = (1..=agent.conversation.last_seq)
                .map(|seq| AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq,
                    appended_at: IDLE_AT.into(),
                    kind: AgentLogKind::OwnerMessage {
                        content: format!("durable owner message {seq}"),
                    },
                })
                .collect();
            state.domain.agent_logs.insert(agent.id.clone(), logs);
            state.domain.agents.insert(agent.id.clone(), agent);
        }
    }
    (store, value)
}

fn queue_fixture_image_update(value: &mut Sandbox) {
    value.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: IDLE_AT.into(),
        observed_version: "image-v2".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "image-v2".into(),
            requested_at: IDLE_AT.into(),
            automatic: false,
            started_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
}

fn operation(value: &Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        value.operation_lease(),
        format!("{}-fixture", value.id),
        kind,
        "old-worker".into(),
        i64::try_from(crate::seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1000,
    )
    .unwrap()
}
