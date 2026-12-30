use super::super::transactions::revive_admission::tests::reserve_message;
use super::*;
use crate::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::runtime_update_lifecycle_tests::pause;
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::store::NumberedReviveClaim;
use crate::sandbox::SandboxReviveCause;
use cma_operation_runner::fenced_timeout::{
    revive::{confirm_revive_stop, ReviveRollbackPort, ReviveStopAuthority},
    QuiescenceAuthority, QuiescenceEvidence,
};
use layer3_adapter::{RuntimeAdoptionRequest, RuntimeHandle, SandboxSpec};

struct StoppedOriginal<'a>(&'a OperationContext);

impl ReviveStopAuthority for StoppedOriginal<'_> {
    fn rollback_context(&self) -> &OperationContext {
        self.0
    }
}

impl ReviveRollbackPort for StoppedOriginal<'_> {
    type Target = RuntimeAdoptionRequest;
    type Permit = ();
    type Error = ();

    async fn read_resume_permit(&self) -> Result<Confirmed<Option<()>>, ()> {
        Ok(Confirmed::Applied(None))
    }

    async fn fence_resume(&self, _: &Self::Target, _: ()) -> Result<bool, ()> {
        panic!("unlaunched Revive must not fence a Resume")
    }

    async fn verify_suspended(&self, _: &Self::Target) -> Result<(), ()> {
        Ok(())
    }

    fn replacement(&self, _: &Self::Target) -> Self::Target {
        panic!("confirmed original stop must not inspect a replacement")
    }

    async fn reserve_suspend(&self, _: &Self::Target) -> Result<Option<()>, ()> {
        panic!("confirmed original stop must not reserve a suspension")
    }

    fn check_rollback_placement(&self) -> Result<bool, ()> {
        panic!("confirmed original stop must not dispatch a suspension")
    }

    async fn stop_replacement(&self, _: &Self::Target, _: ()) -> Result<(), ()> {
        panic!("confirmed original stop must not suspend a replacement")
    }
}

fn allocation_proof(context: &OperationContext) -> QuiescenceProof {
    QuiescenceProof::confirm(
        context,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: context.quiescence_key().to_string(),
                runtime_generation: context.runtime_generation,
                owner_member: context.lease.owner_member.clone(),
                owner_epoch: context.owner_epoch,
            },
            target: context.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
    )
    .unwrap()
}

#[tokio::test]
async fn retained_revive_rollback_rejects_expired_and_stale_claims_and_replays_once() {
    let store = InMemorySandboxStore::default();
    let mut parked = native();
    pause(&mut parked);
    parked.revision = 1;
    store.create_sandbox(parked.clone()).await.unwrap();
    let mut agent =
        crate::sandbox::lifecycle_test_support::agent("agt_revive_terminal", "conversation", 0);
    agent.revision = 1;
    agent.status = crate::sandbox::AgentStatus::Paused;
    store.create_agent(agent.clone()).await.unwrap();
    let ordinary = reserve_message(&store, &parked, &agent, "before-revive").await;
    let admission = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            parked.id.clone(),
            parked.owner.clone(),
            NOW.into(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    let SandboxLifecycleCommandResult::Accepted(admitted) = admission else {
        panic!("native Revive was refused");
    };
    let wake = reserve_message(&store, &admitted.sandbox, &agent, "during-revive").await;
    let interrupted =
        reserve_message(&store, &admitted.sandbox, &agent, "interrupted-in-revive").await;
    let mut cancelled = store
        .get_command(&interrupted.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    let lease_before_control = store.numbered_revive_context(&parked.id).unwrap().lease;
    let control = cma_sandbox_domain::lease::ActiveOpLease::successor(
        agent.operation_lease(),
        "stop-interrupted".into(),
        MajorOpKind::StopAgent,
        "control-owner".into(),
        super::super::transactions::store_clock_ms().unwrap(),
    )
    .unwrap();
    let witness = MemoryReviveCommandInterruption {
        receipt: interrupted.clone(),
        prior_revision: cancelled.revision,
        sandbox_id: parked.id.clone(),
        revive_operation_id: lease_before_control.op_id.clone(),
        revive_originating_fence: lease_before_control.originating_fence(),
        control_operation_id: control.op_id,
        control_kind: control.op_kind,
        control_fence: control.op_fence,
        cutoff_seq: agent.conversation.last_seq,
    };
    cancelled.status = AgentResponseStatus::Cancelled;
    cancelled.revision += 1;
    {
        let mut state = store.lock();
        state
            .agent_commands
            .insert(interrupted.envelope.command_id.clone(), cancelled.clone());
        state
            .revive_command_interruptions
            .insert(interrupted.envelope.command_id.clone(), witness);
    }

    let cause = RollbackCause::EffectRefused;
    let executing = store.numbered_revive_context(&parked.id).unwrap();
    assert_eq!(
        store.mark_revive_fencing_rollback(&executing, Some(cause)),
        Ok(Confirmed::Applied(cause))
    );
    let predecessor = store.numbered_revive_context(&parked.id).unwrap();
    let source = parked.lifecycle.suspended_runtime.as_deref().unwrap();
    let target = RuntimeAdoptionRequest::new(
        source.provision_generation.unwrap(),
        RuntimeHandle::new(&source.runtime_id),
        SandboxSpec {
            sandbox_id: parked.id.to_string(),
            home_volume: parked
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .map(Box::new),
            ..SandboxSpec::default()
        },
    )
    .with_expected_image(&source.runtime_version);
    let before = store.sandbox_events(&parked.id, 0, 20).await.unwrap();
    let stopped = confirm_revive_stop(&StoppedOriginal(&predecessor), target.clone())
        .await
        .unwrap()
        .unwrap();
    let proof = allocation_proof(&predecessor);
    let expired = {
        let mut state = store.lock();
        let row = state.sandboxes.get_mut(&parked.id).unwrap();
        row.lifecycle.op_lease.as_mut().unwrap().lease_until_ms =
            super::super::transactions::store_clock_ms().unwrap() - 1;
        row.clone()
    };
    let expired_context = store.numbered_revive_context(&parked.id).unwrap();
    assert_eq!(expired.operation_lease(), Some(&expired_context.lease));
    let expired_stop = confirm_revive_stop(&StoppedOriginal(&expired_context), target.clone())
        .await
        .unwrap()
        .unwrap();
    let expired_proof = allocation_proof(&expired_context);
    assert_eq!(
        store.publish_retained_revive_rollback(
            &expired_context,
            &expired_proof,
            cause,
            source,
            &expired_stop,
            NOW,
        ),
        Ok(Confirmed::Superseded)
    );
    assert!(matches!(
        store.claim_expired_revive(&expired, "successor").unwrap(),
        NumberedReviveClaim::Applied(_)
    ));
    let current = store.numbered_revive_context(&parked.id).unwrap();
    let current_proof = allocation_proof(&current);
    assert_eq!(
        store.publish_retained_revive_rollback(
            &current,
            &current_proof,
            cause,
            source,
            &stopped,
            NOW
        ),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        store.publish_retained_revive_rollback(&predecessor, &proof, cause, source, &stopped, NOW),
        Ok(Confirmed::StaleFence)
    );
    assert_eq!(
        store.sandbox_events(&parked.id, 0, 20).await.unwrap(),
        before
    );

    let stopped = confirm_revive_stop(&StoppedOriginal(&current), target)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.publish_retained_revive_rollback(
            &current,
            &current_proof,
            RollbackCause::Deadline,
            source,
            &stopped,
            NOW
        ),
        Ok(Confirmed::Superseded)
    );
    let before_pin = store.get_sandbox(&parked.id).await.unwrap().unwrap();
    let before_command = store
        .get_command(&wake.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    let pinned = {
        use crate::sandbox::{
            SandboxHomeRestore, SandboxHomeRestoreEvidence, SandboxHomeRestoreEvidenceKind,
        };
        let mut state = store.lock();
        let row = state.sandboxes.get_mut(&parked.id).unwrap();
        row.lifecycle.home_restore = Some(Box::new(SandboxHomeRestore {
            restore_id: "restore-during-rollback".into(),
            backup_id: "backup-for-restore".into(),
            operation_id: current.lease.op_id.clone(),
            requested_at: NOW.into(),
            requested_by: row.owner.clone(),
            key_sha256: "b".repeat(64),
            evidence: SandboxHomeRestoreEvidence {
                kind: SandboxHomeRestoreEvidenceKind::Gone,
                observed_at: NOW.into(),
                observed_storage_generation: None,
            },
            replace_existing_home: None,
            receipt: None,
        }));
        row.clone()
    };
    assert_eq!(
        store.publish_retained_revive_rollback(
            &current,
            &current_proof,
            cause,
            source,
            &stopped,
            NOW
        ),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(store.get_sandbox(&parked.id).await.unwrap(), Some(pinned));
    assert_eq!(
        store.sandbox_events(&parked.id, 0, 20).await.unwrap(),
        before
    );
    assert_eq!(
        store.get_command(&wake.envelope.command_id).await.unwrap(),
        Some(before_command)
    );
    store.lock().sandboxes.insert(parked.id.clone(), before_pin);
    assert_eq!(
        store.publish_retained_revive_rollback(
            &current,
            &current_proof,
            cause,
            source,
            &stopped,
            NOW
        ),
        Ok(Confirmed::Applied(()))
    );
    let failed = store
        .get_command(&wake.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.receipt, wake);
    assert_eq!(failed.revision, 2);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(
        failed.work.failure,
        Some(CommandFailure {
            code: CommandFailureCode::RuntimeUnavailable,
            at: NOW.into(),
        })
    );
    assert_eq!(
        store
            .get_command(&ordinary.envelope.command_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentResponseStatus::Queued
    );
    assert_eq!(
        store
            .get_command(&interrupted.envelope.command_id)
            .await
            .unwrap(),
        Some(cancelled.clone())
    );
    assert!(!store
        .lock()
        .revive_command_interruptions
        .contains_key(&interrupted.envelope.command_id));
    let paused = store.get_sandbox(&parked.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.operation_lease(), Some(&current.lease));
    assert!(paused.lifecycle.runtime_provision.is_none());
    assert_eq!(
        paused.lifecycle.committed_revive_failure,
        Some((current.lease.op_fence, "runtime_unavailable"))
    );
    let events = store.sandbox_events(&parked.id, 0, 20).await.unwrap();
    let [terminal] = events.strip_prefix(before.as_slice()).unwrap() else {
        panic!("expected one terminal event");
    };
    assert_eq!(
        terminal.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Paused
        }
    );
    assert_eq!(
        store.publish_retained_revive_rollback(
            &current,
            &current_proof,
            cause,
            source,
            &stopped,
            NOW
        ),
        Ok(Confirmed::Replayed(()))
    );
    assert_eq!(
        store.get_command(&wake.envelope.command_id).await.unwrap(),
        Some(failed)
    );
    assert!(!store
        .lock()
        .lifecycle_command_origins
        .contains_key(&wake.envelope.command_id));
    assert_eq!(
        store
            .get_command(&interrupted.envelope.command_id)
            .await
            .unwrap(),
        Some(cancelled)
    );
    assert_eq!(store.get_sandbox(&parked.id).await.unwrap(), Some(paused));
    assert_eq!(
        store.sandbox_events(&parked.id, 0, 20).await.unwrap(),
        events
    );
}
