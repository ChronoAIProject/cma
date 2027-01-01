use layer3_adapter::{
    CheckpointReceipt, HomeSnapshotConversationIdentity, HomeSnapshotExportConversation,
    HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportReceipt, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest,
    HomeSnapshotViewObservation, HomeSnapshotViewReceipt, HomeVolumePolicy, HomeVolumeReceipt,
    WriterState,
};

use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::store::{
    validate_lifecycle_mutation, SandboxCheckpointAgentGuard, SandboxCheckpointMutation,
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxMutationGuard,
};
use crate::sandbox::{
    AgentLogKind, AgentStatus, SandboxBackgroundCheckpoint, SandboxBackgroundCheckpointPlan,
    SandboxBackgroundCheckpointProgress, SandboxCheckpointRef, SandboxEventKind, SandboxHome,
};

const LATER: &str = "2026-09-05T00:31:00Z";
const EXPIRES: &str = "2026-09-05T00:45:00Z";
const HOLDER: &str = "background-worker";

#[tokio::test]
async fn pause_fences_inflight_checkpoint_publication_and_preserves_export_cleanup() {
    let (store, claimed, _) = export_fixture().await;
    let mutation = checkpoint_mutation(&claimed);
    let mut pausing = claimed.clone();
    let lease = operation(&claimed, MajorOpKind::PauseSandbox);
    pausing.begin_pause(NOW.into(), None, lease).unwrap();
    store
        .lock()
        .sandboxes
        .insert(pausing.id.clone(), pausing.clone());
    assert_eq!(
        store.publish_sandbox_checkpoint(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    let stored = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
    assert_eq!(stored, pausing);
    assert!(stored.lifecycle.checkpoints.latest.is_none());
    assert_eq!(
        stored.lifecycle.background_checkpoint,
        claimed.lifecycle.background_checkpoint
    );
}

#[tokio::test]
async fn abandoned_export_claim_cannot_publish_under_replacement_custody() {
    let (store, claimed, _) = export_fixture().await;
    let mutation = checkpoint_mutation(&claimed);
    let mut replacement = claimed.clone();
    replacement
        .claim_background_checkpoint(
            "replacement-worker".into(),
            EXPIRES.into(),
            "2026-09-05T00:46:00Z".into(),
        )
        .unwrap();
    store
        .lock()
        .sandboxes
        .insert(replacement.id.clone(), replacement.clone());
    assert_eq!(
        store.publish_sandbox_checkpoint(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&claimed.id).await.unwrap(),
        Some(replacement)
    );
}

#[tokio::test]
async fn checkpoint_publication_is_complete_guarded_and_gap_free() {
    let (store, claimed, agents) = export_fixture().await;
    let mutation = checkpoint_mutation(&claimed);
    let checkpoint = mutation.checkpoint.clone();
    store
        .publish_sandbox_checkpoint(mutation.clone())
        .await
        .unwrap();
    let stored = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
    assert_eq!(stored.lifecycle.checkpoints.latest, Some(checkpoint));
    assert!(capture(&stored).progress.published);
    assert_eq!(stored.revision, claimed.revision + 1);
    assert_eq!(stored.status, SandboxStatus::Active);
    assert_eq!(
        store.publish_sandbox_checkpoint(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    for agent in agents {
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
}

#[tokio::test]
async fn checkpoint_publication_rejects_an_incomplete_conversation_set_atomically() {
    let (store, claimed, _) = export_fixture().await;
    let mut mutation = checkpoint_mutation(&claimed);
    mutation.checkpoint.conversations.pop();
    assert!(store.publish_sandbox_checkpoint(mutation).await.is_err());
    assert_eq!(store.get_sandbox(&claimed.id).await.unwrap(), Some(claimed));
    assert!(store.lock().checkpoints.is_empty());
}

#[tokio::test]
async fn background_checkpoint_accepts_an_exact_empty_captured_agent_set() {
    let store = InMemorySandboxStore::default();
    let mut current = uploaded(active(), &[]);
    claim(&mut current);
    store
        .lock()
        .sandboxes
        .insert(current.id.clone(), current.clone());
    store
        .publish_sandbox_checkpoint(checkpoint_mutation(&current))
        .await
        .unwrap();
    let stored = store.get_sandbox(&current.id).await.unwrap().unwrap();
    assert!(stored
        .lifecycle
        .checkpoints
        .latest
        .unwrap()
        .conversations
        .is_empty());
}

#[tokio::test]
async fn checkpoint_metadata_retains_only_the_latest_complete_generation() {
    let store = InMemorySandboxStore::default();
    let mut value = active();
    let agents = seed_agents(&store).await;
    for epoch in 1..=3 {
        value = uploaded(value, &agents);
        claim(&mut value);
        store
            .lock()
            .sandboxes
            .insert(value.id.clone(), value.clone());
        let request = checkpoint_mutation(&value);
        assert_eq!(request.checkpoint.epoch, epoch);
        store.publish_sandbox_checkpoint(request).await.unwrap();
        value = store.get_sandbox(&value.id).await.unwrap().unwrap();
        claim(&mut value);
        let fence = capture(&value).work.lease.as_ref().unwrap().fence;
        value
            .complete_background_checkpoint_cleanup(HOLDER, fence, NOW.into())
            .unwrap();
        assert_eq!(
            value.lifecycle.checkpoints.latest.as_ref().unwrap().epoch,
            epoch
        );
    }
    let state = store.lock();
    assert_eq!(state.checkpoints.len(), 1);
    assert_eq!(state.checkpoints.values().next().unwrap().epoch, 3);
}

#[tokio::test]
async fn frozen_checkpoint_survives_an_agent_revision_change_since_capture() {
    let (store, claimed, agents) = export_fixture().await;
    let mutation = checkpoint_mutation(&claimed);
    let mut changed = agents[0].clone();
    changed.revision += 1;
    changed.updated_at = LATER.into();
    store
        .save_agent(agents[0].revision, changed.clone())
        .await
        .unwrap();
    let expected = mutation.checkpoint.clone();
    store.publish_sandbox_checkpoint(mutation).await.unwrap();
    assert_eq!(store.get_agent(&changed.id).await.unwrap(), Some(changed));
    let stored = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
    assert_eq!(stored.lifecycle.checkpoints.latest, Some(expected));
}

#[tokio::test]
async fn frozen_checkpoint_does_not_rewind_new_log_content() {
    let (store, claimed, agents) = export_fixture().await;
    let mutation = checkpoint_mutation(&claimed);
    store
        .append_agent_log(
            &agents[0].id,
            LATER.into(),
            AgentLogKind::AgentMessage {
                content: "completed after capture".into(),
            },
        )
        .await
        .unwrap();
    store
        .lock()
        .agents
        .get_mut(&agents[0].id)
        .unwrap()
        .conversation
        .last_seq += 1;
    let logs = store.agent_log(&agents[0].id, 0, 10).await.unwrap();
    store.publish_sandbox_checkpoint(mutation).await.unwrap();
    assert_eq!(store.agent_log(&agents[0].id, 0, 10).await.unwrap(), logs);
    assert_eq!(
        store
            .get_agent(&agents[0].id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .last_seq,
        2
    );
}

#[tokio::test]
async fn background_checkpoint_rejects_live_capture_guards() {
    let (store, claimed, agents) = export_fixture().await;
    let mut mutation = checkpoint_mutation(&claimed);
    mutation.agents = agents
        .iter()
        .map(SandboxCheckpointAgentGuard::capture)
        .collect();
    assert_eq!(
        store.publish_sandbox_checkpoint(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_sandbox(&claimed.id).await.unwrap(), Some(claimed));
    assert!(store.lock().checkpoints.is_empty());
}

#[tokio::test]
async fn checkpoint_refuses_corrupt_archive_evidence_atomically() {
    let (store, claimed, _) = export_fixture().await;
    let mut mutation = checkpoint_mutation(&claimed);
    mutation.checkpoint.conversations[0].archive_sha256 = "d".repeat(64);
    assert!(store.publish_sandbox_checkpoint(mutation).await.is_err());
    assert_eq!(store.get_sandbox(&claimed.id).await.unwrap(), Some(claimed));
    assert!(store.lock().checkpoints.is_empty());
}

#[tokio::test]
async fn all_live_agent_transition_and_logs_commit_atomically() {
    let (store, claimed, agents) = pause_fixture().await;
    let mutation = pause_agents_mutation(&claimed, &agents);

    store.commit_numbered_sandbox_lifecycle(mutation).unwrap();

    let stored = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
    assert_eq!(stored.status, SandboxStatus::Pausing);
    assert_eq!(
        stored.in_flight_operation(),
        Some(&operation(&claimed, MajorOpKind::PauseSandbox))
    );
    assert_eq!(stored.lifecycle.home, claimed.lifecycle.home);
    let receipt = store.lock().pause_parking[&claimed.id].clone();
    let lease = stored.in_flight_operation().unwrap();
    assert_eq!(receipt.operation_id, lease.op_id);
    assert_eq!(receipt.originating_fence, lease.originating_fence());
    let mut expected: Vec<_> = agents
        .iter()
        .map(|agent| (agent.id.clone(), agent.operation_fence() + 1))
        .collect();
    expected.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(receipt.agents, expected);
    for original in agents {
        let parked = store.get_agent(&original.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.operation_fence(), original.operation_fence() + 1);
        assert_eq!(parked.revision, original.revision + 1);
        assert_eq!(
            parked.conversation.last_seq,
            original.conversation.last_seq + 1
        );
        let log = store.agent_log(&parked.id, 0, 10).await.unwrap();
        assert_eq!(log.last().unwrap().seq, parked.conversation.last_seq);
        assert!(matches!(
            log.last().unwrap().kind,
            AgentLogKind::StatusChanged {
                to: AgentStatus::Paused,
                ..
            }
        ));
    }
}

#[tokio::test]
async fn pause_publication_checks_the_store_clock_under_current_custody() {
    let now_ms = i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
    for (lease_open, deadline_open) in [(false, true), (true, false), (true, true)] {
        let store = InMemorySandboxStore::default();
        let parent = active();
        store.create_sandbox(parent.clone()).await.unwrap();
        let admitted_at = if !deadline_open {
            now_ms
                - i64::try_from(MajorOpKind::PauseSandbox.hard_deadline().as_millis()).unwrap()
                - 1
        } else if !lease_open {
            now_ms - i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap() - 1
        } else {
            now_ms
        };
        let mut lease = ActiveOpLease::successor(
            parent.operation_lease(),
            "pause-publication".into(),
            MajorOpKind::PauseSandbox,
            "worker".into(),
            admitted_at,
        )
        .unwrap();
        let mut pausing = parent.clone();
        pausing
            .begin_pause(NOW.into(), None, lease.clone())
            .unwrap();
        store
            .commit_numbered_sandbox_lifecycle(SandboxLifecycleMutation {
                guard: SandboxMutationGuard::capture(&parent),
                sandbox: pausing.clone(),
                agents: Vec::new(),
                agent_scope: SandboxLifecycleAgentScope::AllLive,
                appended_at: NOW.into(),
                events: vec![SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Active,
                    to: SandboxStatus::Pausing,
                }],
            })
            .unwrap();
        if !deadline_open {
            lease = lease.take_over("replacement".into(), now_ms).unwrap();
            pausing.hydrate_operation_lease(Some(lease.clone()));
            store
                .lock()
                .sandboxes
                .insert(parent.id.clone(), pausing.clone());
        }
        let before = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        let mut paused = pausing.clone();
        paused
            .complete_lifecycle_runtime_suspension(&lease.owner_member, lease.op_fence, NOW.into())
            .unwrap();
        let event = SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Paused,
        };
        let publication = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&pausing),
            sandbox: paused.clone(),
            agents: Vec::new(),
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: NOW.into(),
            events: vec![event.clone()],
        };
        let outcome = store.commit_numbered_sandbox_lifecycle(publication.clone());
        let after = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        if lease_open && deadline_open {
            assert_eq!(outcome, Ok(()));
            assert_eq!(after, paused);
            let [terminal] = events.strip_prefix(before.as_slice()).unwrap() else {
                panic!("expected one Pause terminal event");
            };
            assert_eq!(terminal.kind, event);
        } else {
            assert_eq!(outcome, Err(SandboxStoreError::Conflict));
            assert_eq!(after, pausing.clone());
            assert_eq!(events, before);
            assert_eq!(
                store.commit_sandbox_lifecycle(publication).await,
                Err(SandboxStoreError::Conflict),
            );
            assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(pausing));
            assert_eq!(
                store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
                before
            );
        }
    }
}

#[tokio::test]
async fn pause_rollback_publication_restores_only_the_current_parked_cohort_once() {
    use crate::sandbox::store::{
        NumberedPauseClaim, SandboxLifecycleCommand, SandboxLifecycleCommandResult,
        SandboxLifecycleCommandStore,
    };
    use cma_operation_runner::fenced_timeout::{
        Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        QuiescenceTarget, RollbackCause,
    };

    fn confirm(context: &OperationContext) -> QuiescenceProof {
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &context.quiescence_target
        else {
            panic!("expected retained runtime")
        };
        QuiescenceProof::confirm(
            context,
            QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: context.quiescence_key().to_string(),
                    runtime_generation: context.runtime_generation,
                    owner_member: context.lease.owner_member.clone(),
                    owner_epoch: context.owner_epoch,
                },
                runtime_id: runtime_id.clone(),
                boot_id: boot_id.clone(),
                home_identity: home_identity.clone(),
                suspend_dispatch_closed: true,
                original_runtime_ready: true,
            },
        )
        .unwrap()
    }

    let store = InMemorySandboxStore::default();
    let mut parent = active();
    parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut children = [
        ("agt_restore", AgentStatus::Ready),
        ("agt_displaced", AgentStatus::Ready),
        ("agt_already_paused", AgentStatus::Paused),
    ]
    .map(|(id, status)| {
        let mut child = agent(id, id, 0);
        child.revision = 1;
        child.status = status;
        child.conversation.runtime_generation = Some(4);
        child
    });
    for child in &children {
        store.create_agent(child.clone()).await.unwrap();
    }
    let SandboxLifecycleCommandResult::Accepted(admitted) = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            parent.id.clone(),
            parent.owner.clone(),
            NOW.into(),
            None,
        ))
        .await
        .unwrap()
    else {
        panic!("Pause admission refused")
    };
    let SandboxLifecycleCommandResult::Accepted(cancelled) = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            parent.id.clone(),
            parent.owner.clone(),
            NOW.into(),
            crate::sandbox::SandboxReviveCause::TriggerLaunch,
        ))
        .await
        .unwrap()
    else {
        panic!("Pause cancellation was not scheduled")
    };
    let stale = {
        let mut state = store.lock();
        let mut context = state.pause_authority[&parent.id].context.clone();
        let locked = state.sandboxes.get_mut(&parent.id).unwrap();
        assert_eq!(&*locked, &cancelled.sandbox);
        let mut expired = locked.in_flight_operation().unwrap().clone();
        expired.lease_until_ms = super::transactions::store_clock_ms().unwrap();
        locked.hydrate_operation_lease(Some(expired.clone()));
        context.lease = expired;
        context
    };
    let expiry_proof = confirm(&stale);
    let cause = RollbackCause::EffectRefused;
    let event_before = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert_eq!(
        store.publish_retained_pause_cancellation(&stale, &expiry_proof, cause, NOW),
        Ok(Confirmed::Superseded)
    );
    let expired = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let NumberedPauseClaim::Applied(lease) =
        store.claim_expired_pause(&expired, "successor").unwrap()
    else {
        panic!("expected an expired rollback successor")
    };
    assert_eq!(
        lease.deadline_at_ms,
        admitted.sandbox.operation_lease().unwrap().deadline_at_ms
    );
    assert_eq!(lease.originating_fence(), stale.lease.originating_fence());
    let mut current = stale.clone();
    current.lease = lease;
    assert_eq!(
        store.publish_retained_pause_cancellation(&stale, &expiry_proof, cause, NOW),
        Ok(Confirmed::StaleFence)
    );
    let mut other_boot = current.clone();
    let QuiescenceTarget::RetainedRuntime { boot_id, .. } = &mut other_boot.quiescence_target
    else {
        panic!("expected the original boot")
    };
    *boot_id = "b".repeat(32);
    assert_eq!(
        store.publish_retained_pause_cancellation(&other_boot, &confirm(&other_boot), cause, NOW),
        Ok(Confirmed::Superseded)
    );
    let proof = confirm(&current);
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &expiry_proof, cause, NOW),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, RollbackCause::CreateCredentialExpiry, NOW),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, RollbackCause::Deadline, NOW),
        Ok(Confirmed::Superseded)
    );

    let original_parking = store.lock().pause_parking[&parent.id].clone();
    let mut foreign_operation = original_parking.clone();
    foreign_operation.operation_id = "foreign-pause".into();
    let mut foreign_origin = original_parking.clone();
    foreign_origin.originating_fence = current.lease.op_fence;
    for foreign in [foreign_operation, foreign_origin] {
        store
            .lock()
            .pause_parking
            .insert(parent.id.clone(), foreign);
        assert_eq!(
            store.publish_retained_pause_cancellation(&current, &proof, cause, NOW),
            Err(SandboxStoreError::Conflict),
        );
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
            event_before
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
            SandboxStatus::Pausing
        );
    }
    store
        .lock()
        .pause_parking
        .insert(parent.id.clone(), original_parking);

    let [ready, displaced, already_paused] = &mut children;
    let parked = store.get_agent(&ready.id).await.unwrap().unwrap();
    *displaced = store.get_agent(&displaced.id).await.unwrap().unwrap();
    let previous_revision = displaced.revision;
    displaced.revision += 1;
    displaced.hydrate_operation_fence(displaced.operation_fence() + 1);
    store
        .save_agent(previous_revision, displaced.clone())
        .await
        .unwrap();
    let before_log = store.agent_log(&ready.id, 0, 20).await.unwrap();
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        event_before
    );
    let parent_before = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    {
        let mut state = store.lock();
        state
            .agents
            .get_mut(&ready.id)
            .unwrap()
            .conversation
            .last_seq += 1;
    }
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, cause, NOW),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().as_ref(),
        Some(&parent_before)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        event_before
    );
    {
        let mut state = store.lock();
        assert_eq!(state.agent_logs.get(&ready.id), Some(&before_log));
        assert!(state.pause_parking.contains_key(&parent.id));
        let row = state.agents.get_mut(&ready.id).unwrap();
        row.conversation.last_seq = parked.conversation.last_seq;
        assert_eq!(&*row, &parked);
    }
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, cause, NOW),
        Ok(Confirmed::Applied(()))
    );
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, cause, NOW),
        Ok(Confirmed::Replayed(()))
    );
    assert_eq!(
        store.publish_retained_pause_cancellation(&current, &proof, RollbackCause::Deadline, NOW),
        Ok(Confirmed::Superseded)
    );
    let mut other_attempt = current.clone();
    other_attempt.attempt += 1;
    assert_eq!(
        store.publish_retained_pause_cancellation(&other_attempt, &confirm(&other_attempt), cause, NOW),
        Ok(Confirmed::Superseded)
    );
    let restored = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(restored.status, SandboxStatus::Active);
    assert_eq!(restored.runtime, parent.runtime);
    assert_eq!(restored.lifecycle.home, parent.lifecycle.home);
    assert_eq!(restored.operation_lease(), Some(&current.lease));
    let result = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(result.status, AgentStatus::Ready);
    assert_eq!(result.conversation.runtime_generation, Some(4));
    assert_eq!(result.operation_fence(), parked.operation_fence());
    assert_eq!(result.revision, parked.revision + 1);
    assert_eq!(
        store.get_agent(&displaced.id).await.unwrap().as_ref(),
        Some(&*displaced)
    );
    assert_eq!(
        store.get_agent(&already_paused.id).await.unwrap().as_ref(),
        Some(&*already_paused)
    );
    let log = store.agent_log(&ready.id, 0, 20).await.unwrap();
    let [resume] = log.strip_prefix(before_log.as_slice()).unwrap() else {
        panic!("expected exactly one restored Agent log");
    };
    assert_eq!(
        resume.kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready
        }
    );
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let [terminal, child] = events.strip_prefix(event_before.as_slice()).unwrap() else {
        panic!("expected one terminal event and one Agent restoration");
    };
    assert_eq!(
        terminal.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Active
        }
    );
    assert_eq!(
        child.kind,
        SandboxEventKind::AgentStatusChanged {
            agent_id: ready.id.clone(),
            from: AgentStatus::Paused,
            to: AgentStatus::Ready
        }
    );
}

#[tokio::test]
async fn stale_agent_revision_leaves_every_aggregate_and_event_unchanged() {
    let (store, claimed, agents) = pause_fixture().await;
    let mut mutation = pause_agents_mutation(&claimed, &agents);
    mutation.agents[1].expected_revision += 1;
    let before_sandbox = store.get_sandbox(&claimed.id).await.unwrap().unwrap();
    let before_agents = store
        .sandbox_agents(&claimed.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    let before_events = store.sandbox_events(&claimed.id, 0, 20).await.unwrap();

    assert_eq!(
        store.commit_sandbox_lifecycle(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&claimed.id).await.unwrap(),
        Some(before_sandbox)
    );
    assert_eq!(
        store
            .sandbox_agents(&claimed.id, &PageRequest::default())
            .await
            .unwrap()
            .items,
        before_agents
    );
    assert_eq!(
        store.sandbox_events(&claimed.id, 0, 20).await.unwrap(),
        before_events
    );
}

#[tokio::test]
async fn all_live_scope_rejects_a_partial_agent_set() {
    let (store, claimed, agents) = pause_fixture().await;
    let mut mutation = pause_agents_mutation(&claimed, &agents);
    mutation.agents.pop();

    assert_eq!(
        store.commit_sandbox_lifecycle(mutation).await,
        Err(SandboxStoreError::Conflict)
    );
    for agent in agents {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().unwrap().status,
            AgentStatus::Ready
        );
    }
}

#[tokio::test]
async fn lifecycle_phase_rejects_unrelated_sandbox_changes() {
    let (store, claimed, agents) = pause_fixture().await;
    let mut mutation = pause_agents_mutation(&claimed, &agents);
    mutation.sandbox.last_activity_at = LATER.into();

    assert!(matches!(
        store.commit_sandbox_lifecycle(mutation).await,
        Err(SandboxStoreError::InvalidTransaction(_))
    ));
}

#[tokio::test]
async fn sandbox_agent_reads_are_scoped_and_cursor_bounded() {
    let (store, claimed, agents) = pause_fixture().await;
    let mut foreign = agent("agt_foreign", "conversation-foreign", 1);
    foreign.revision = 1;
    foreign.sandbox_id = SandboxId("sbx_foreign".into());
    store.create_agent(foreign).await.unwrap();

    let first = store
        .sandbox_agents(&claimed.id, &PageRequest::new(1, None).unwrap())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 1);
    let second = store
        .sandbox_agents(
            &claimed.id,
            &PageRequest::new(1, first.next.clone()).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_ne!(first.items[0].id, second.items[0].id);
    assert_eq!(
        [first.items[0].id.clone(), second.items[0].id.clone()]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        agents
            .into_iter()
            .map(|agent| agent.id)
            .collect::<std::collections::BTreeSet<_>>()
    );
}

async fn seed_agents(store: &InMemorySandboxStore) -> Vec<Agent> {
    let mut agents = vec![
        agent("agt_a", "conversation-a", 1),
        agent("agt_b", "conversation-b", 1),
    ];
    for agent in &mut agents {
        agent.revision = 1;
        store.create_agent(agent.clone()).await.unwrap();
        store
            .append_agent_log(
                &agent.id,
                NOW.into(),
                AgentLogKind::AgentMessage {
                    content: "prior output".into(),
                },
            )
            .await
            .unwrap();
    }
    agents
}

async fn export_fixture() -> (InMemorySandboxStore, Sandbox, Vec<Agent>) {
    let store = InMemorySandboxStore::default();
    let agents = seed_agents(&store).await;
    let mut value = uploaded(active(), &agents);
    claim(&mut value);
    store
        .lock()
        .sandboxes
        .insert(value.id.clone(), value.clone());
    (store, value, agents)
}

fn operation(value: &Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(
        value.operation_lease(),
        format!("{}-lifecycle", value.id),
        kind,
        "worker".into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
    )
    .unwrap()
}

async fn pause_fixture() -> (InMemorySandboxStore, Sandbox, Vec<Agent>) {
    let store = InMemorySandboxStore::default();
    let value = active();
    let agents = seed_agents(&store).await;
    store
        .lock()
        .sandboxes
        .insert(value.id.clone(), value.clone());
    (store, value, agents)
}

fn checkpoint_mutation(current: &Sandbox) -> SandboxCheckpointMutation {
    let checkpoint = sealed(current);
    let mut sandbox = current.clone();
    let lease = capture(current).work.lease.as_ref().unwrap();
    sandbox
        .publish_background_checkpoint(checkpoint.clone(), &lease.holder, lease.fence, NOW.into())
        .unwrap();
    SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(current),
        agents: Vec::new(),
        nonblocking: true,
        checkpoint,
        sandbox,
        appended_at: NOW.into(),
    }
}

fn active() -> Sandbox {
    let mut value = sandbox();
    value.runtime.as_mut().unwrap().provision_generation = Some(4);
    value.lifecycle.runtime_generation_high_water = 4;
    let mut home = SandboxHome::reserve(
        &value.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "cma-home-v1".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "retained-home".into(),
        storage_generation: "original-storage-generation".into(),
    })
    .unwrap();
    value.lifecycle.home = Some(Box::new(home));
    value.revision = 1;
    value.validate().unwrap();
    value
}

fn plan(value: &Sandbox, agents: &[Agent]) -> SandboxBackgroundCheckpointPlan {
    let epoch = value.next_checkpoint_epoch().unwrap();
    SandboxBackgroundCheckpointPlan {
        snapshot: HomeSnapshotRequest {
            capture_id: format!("{}-checkpoint-{epoch}", value.id),
            epoch,
            home: value.lifecycle.home.as_ref().unwrap().attachment().unwrap(),
            snapshot_class: "cma-home-v1".into(),
        },
        runtime: value.runtime.clone().unwrap(),
        conversations: agents
            .iter()
            .map(|agent| HomeSnapshotConversationIdentity {
                agent_id: agent.id.to_string(),
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            })
            .collect(),
        image: format!("registry/runtime@sha256:{}", "a".repeat(64)),
    }
}

fn capture(value: &Sandbox) -> &SandboxBackgroundCheckpoint {
    value.lifecycle.background_checkpoint.as_deref().unwrap()
}

fn mutation(current: &Sandbox, next: Sandbox) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        appended_at: next.updated_at.clone(),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        events: Vec::new(),
    }
}

fn begin(value: &mut Sandbox, agents: &[Agent]) {
    let current = value.clone();
    value
        .begin_background_checkpoint(plan(value, agents), NOW.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
}

fn claim(value: &mut Sandbox) -> u64 {
    let current = value.clone();
    value
        .claim_background_checkpoint(HOLDER.into(), NOW.into(), EXPIRES.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
    capture(value).work.lease.as_ref().unwrap().fence
}

fn advance(value: &mut Sandbox, progress: SandboxBackgroundCheckpointProgress) {
    let fence = claim(value);
    let current = value.clone();
    value
        .advance_background_checkpoint(progress, HOLDER, fence, NOW.into(), NOW.into())
        .unwrap();
    validate_lifecycle_mutation(&current, &[], &mutation(&current, value.clone())).unwrap();
}

fn snapshot_observation(value: &Sandbox, ready: bool) -> HomeSnapshotObservation {
    let request = &capture(value).plan.snapshot;
    HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: request.capture_id.clone(),
            request_sha256: request.computed_sha256(),
            snapshot_reference: "snapshot".into(),
            snapshot_generation: "original-snapshot-uid".into(),
        },
        ready,
        captured_at: ready.then(|| NOW.into()),
    }
}

fn uploaded(mut value: Sandbox, agents: &[Agent]) -> Sandbox {
    begin(&mut value, agents);
    let mut progress = capture(&value).progress.clone();
    progress.snapshot = Some(snapshot_observation(&value, false));
    advance(&mut value, progress.clone());
    // Simulate a restart while CSI is still copying.
    value = serde_json::from_slice(&serde_json::to_vec(&value).unwrap()).unwrap();
    progress.snapshot = Some(snapshot_observation(&value, true));
    advance(&mut value, progress.clone());
    let export = capture(&value).export_request().unwrap();
    let digest = export.computed_sha256().unwrap();
    progress.view = Some(HomeSnapshotViewObservation {
        receipt: HomeSnapshotViewReceipt {
            request_sha256: digest.clone(),
            volume_reference: format!("cma-view-{}", &digest[..52]),
            volume_generation: "view-uid".into(),
        },
        bound_volume: None,
    });
    advance(&mut value, progress.clone());
    // The exporter is admitted while the view still awaits a consumer.
    let job = capture(&value).job_request().unwrap();
    let digest = job.computed_sha256().unwrap();
    progress.job = Some(HomeSnapshotExportJobObservation {
        receipt: HomeSnapshotExportJobReceipt {
            request_sha256: digest.clone(),
            pod_reference: format!("cma-export-{}", &digest[..48]),
            pod_generation: "exporter-uid".into(),
        },
        view: progress.view.clone().unwrap(),
        phase: HomeSnapshotExportJobPhase::Pending,
    });
    advance(&mut value, progress.clone());
    progress.job.as_mut().unwrap().view.bound_volume = Some("derived-pv".into());
    progress.job.as_mut().unwrap().phase = HomeSnapshotExportJobPhase::Ready;
    advance(&mut value, progress.clone());
    progress.uploaded = Some(HomeSnapshotExportReceipt {
        request_sha256: export.computed_sha256().unwrap(),
        archive_bytes: 123,
        checkpoint: CheckpointReceipt {
            epoch: export.snapshot.epoch,
            object_reference: format!("home-{}.cma", "b".repeat(64)),
            sha256: "b".repeat(64),
            writers: WriterState::Resumed,
        },
        conversations: export
            .conversations
            .iter()
            .map(|identity| HomeSnapshotExportConversation {
                identity: identity.clone(),
                archive_sha256: "c".repeat(64),
            })
            .collect(),
    });
    advance(&mut value, progress);
    value
}

fn sealed(value: &Sandbox) -> SandboxCheckpointRef {
    let capture = capture(value);
    SandboxCheckpointRef::seal_export(
        &capture.export_request().unwrap(),
        capture.progress.uploaded.as_ref().unwrap(),
    )
    .unwrap()
}

fn pause_agents_mutation(claimed: &Sandbox, agents: &[Agent]) -> SandboxLifecycleMutation {
    let mut next_sandbox = claimed.clone();
    let lease = operation(claimed, MajorOpKind::PauseSandbox);
    next_sandbox.begin_pause(NOW.into(), None, lease).unwrap();
    let mut events = vec![SandboxEventKind::StatusChanged {
        from: SandboxStatus::Active,
        to: SandboxStatus::Pausing,
    }];
    let changes = agents
        .iter()
        .map(|current| {
            let mut next = current.clone();
            next.transition(AgentStatus::Paused, NOW.into(), None)
                .unwrap();
            next.conversation.last_seq += 1;
            let log = AgentLogKind::StatusChanged {
                from: current.status,
                to: AgentStatus::Paused,
            };
            events.push(SandboxEventKind::AgentStatusChanged {
                agent_id: current.id.clone(),
                from: current.status,
                to: AgentStatus::Paused,
            });
            SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs: vec![log],
            }
        })
        .collect();
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(claimed),
        sandbox: next_sandbox,
        agents: changes,
        agent_scope: SandboxLifecycleAgentScope::AllLive,
        appended_at: NOW.into(),
        events,
    }
}
