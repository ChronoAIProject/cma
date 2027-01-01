use super::{cancellation::claim_restart, *};
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use cma_core_store::guarded::TransitionOutcome;
use layer2_core::sandbox::store::AgentRestartDispatch;

pub(super) async fn reserve_restart_rollback(
    store: &MongoSandboxStore,
    claimed: &Agent,
    cause: RollbackCause,
    at: &str,
) -> Agent {
    use layer2_core::sandbox::lifecycle::OpExecPhase;

    let lease = claimed.operation_lease().unwrap();
    assert_eq!(
        store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(claimed),
                reason: AgentStopReason::Owner,
                requested_at: at.into(),
            })
            .await,
        Err(AgentControlStoreError::StatusConflict {
            status: AgentStatus::Restarting,
        }),
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap().as_ref(),
        Some(claimed)
    );
    assert_eq!(
        store
            .reserve_scoped_restart_rollback(claimed, lease, Some(cause))
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let pending = store.get_agent(&claimed.id).await.unwrap().unwrap();
    let rollback = pending.operation_lease().unwrap();
    assert_eq!(pending.status, AgentStatus::Restarting);
    assert_eq!(rollback.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(rollback.op_id, lease.op_id);
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_fence, claimed.operation_fence());
    assert_eq!(rollback.originating_fence(), lease.originating_fence());
    assert_eq!(pending.work.cleanup_debt, claimed.work.cleanup_debt);
    assert!(pending.work.lease.is_none());
    assert_eq!(
        store
            .reserve_scoped_restart_rollback(&pending, rollback, None)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap().as_ref(),
        Some(&pending)
    );
    pending
}

pub(super) async fn settle_restart_rollback(
    store: &MongoSandboxStore,
    pending: &Agent,
    stopped: &Agent,
    source: &AgentRestartSource,
    at: &str,
) -> Agent {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use cma_core_store::{
        agent_control_transaction::restart_rollback::RESTART_ROLLBACK_RESERVATION,
        agent_stop_evidence::RESTART_ROLLBACK_STOP,
    };
    use layer3_adapter::wire::v4::{
        MutationProvenance, RuntimeIdentity, StopAgentPayload, StopAgentReceipt,
    };
    use layer3_adapter::wire::{FencedReceipt, FencedRequest};

    let lease = pending.operation_lease().unwrap();
    let authority = lease.op_fence + 1;
    let key = lease
        .effect_keys(pending.id.as_str())
        .supervisor_operation_key(RESTART_ROLLBACK_STOP);
    let runtime = &source.stop.runtime;
    let receipt = |boot_id: &str| {
        let slot = layer3_adapter::AgentSlot::new(pending.id.as_str());
        let request = FencedRequest::new_v4(
            authority,
            StopAgentPayload {
                rt_op_id: key.to_string(),
                slot: slot.clone(),
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: runtime.sandbox_id.to_string(),
                    generation: runtime.generation,
                    home_identity: runtime.home_identity.clone(),
                    boot_id: boot_id.into(),
                },
                workspace_id: Some(pending.workspace_id.to_string()),
            },
        );
        let response = FencedReceipt::new(
            authority,
            StopAgentReceipt {
                rt_op_id: key.to_string(),
                slot,
                live_processes: 0,
            },
        );
        DurableAgentControlReceipt::stop(&request, response).unwrap()
    };

    let invalid = receipt(&"b".repeat(32));
    assert_eq!(
        store
            .finish_scoped_restart_rollback(pending, lease, &invalid, at)
            .await,
        Err(SandboxStoreError::Conflict),
    );
    assert_eq!(
        store.get_agent(&pending.id).await.unwrap().as_ref(),
        Some(pending)
    );

    let acknowledgement = receipt(&runtime.boot_id);
    assert_eq!(
        store
            .finish_scoped_restart_rollback(pending, lease, &acknowledgement, at)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let restored = store.get_agent(&pending.id).await.unwrap().unwrap();
    assert_eq!(restored.status, AgentStatus::Stopped);
    assert_eq!(restored.stopped_at.as_deref(), Some(at));
    assert_eq!(restored.stop_reason, stopped.stop_reason);
    assert_eq!(restored.conversation, stopped.conversation);
    assert_eq!(restored.work.receipts, pending.work.receipts);
    assert!(restored.work.cleanup_debt.is_empty());
    assert!(restored.operation_lease().is_none());
    assert_eq!(restored.revision, pending.revision + 1);
    assert_eq!(restored.operation_fence(), authority);
    assert_eq!(
        store
            .finish_scoped_restart_rollback(pending, lease, &acknowledgement, at)
            .await
            .unwrap(),
        TransitionOutcome::StaleFence,
    );
    let row = store
        .agents
        .find_one(doc! {"_id": restored.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key(RESTART_ROLLBACK_RESERVATION));
    let finality = row.get_document("agent_restart_rollback_finality").unwrap();
    let reservation = finality.get_document("reservation").unwrap();
    assert_eq!(reservation.get_str("operation_id").unwrap(), lease.op_id);
    assert_eq!(
        reservation.get_i64("authority_fence").unwrap(),
        i64::try_from(authority).unwrap()
    );
    assert_eq!(
        finality.get("receipt"),
        Some(&mongodb::bson::serialize_to_bson(&acknowledgement).unwrap()),
    );
    restored
}

pub(super) async fn exercise_dispatched_teardown(
    store: &MongoSandboxStore,
    stopped: &Agent,
    armed: AgentRestartDispatch,
    acceptance: &layer2_core::sandbox::store::AgentRestartAcceptance,
) {
    let pending = reserve_restart_rollback(
        store,
        &armed.claimed,
        RollbackCause::EffectRefused,
        &armed.dispatched_at,
    )
    .await;
    assert_eq!(
        store.prepare_agent_restart_dispatch(armed.clone()).await,
        Err(SandboxStoreError::Conflict),
    );
    let recorded = store.agent_restart_work(&pending).await.unwrap();
    assert_eq!(recorded.dispatched_open.as_ref(), Some(&armed.open));
    assert_eq!(&recorded.acceptance, acceptance);

    let incumbent = pending.operation_lease().unwrap();
    let expired = store
        .agents
        .update_one(
            doc! {
                "_id": pending.id.as_str(),
                "op_lease": mongodb::bson::serialize_to_document(incumbent).unwrap(),
            },
            doc! {"$set": {"op_lease.lease_until_ms": 0_i64}},
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    let claimed = claim_restart(store, &pending, "teardown-worker", 2, SystemTime::now()).await;
    let successor = claimed.operation_lease().unwrap();
    assert!(successor.op_fence > incumbent.op_fence);
    assert_eq!(successor.op_id, incumbent.op_id);
    assert_eq!(successor.originating_fence(), incumbent.originating_fence());
    assert_eq!(
        store
            .reserve_scoped_restart_rollback(&pending, incumbent, None)
            .await
            .unwrap(),
        TransitionOutcome::StaleFence,
    );
    assert_eq!(
        store
            .reserve_scoped_restart_rollback(&claimed, successor, None)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let source = acceptance.source.as_ref().unwrap();
    let restored =
        settle_restart_rollback(store, &claimed, stopped, source, &armed.dispatched_at).await;
    let mut replay = request(&restored, source, "dispatch", [1; 32]);
    replay.observed_process = None;
    assert_eq!(
        &store.schedule_agent_restart(replay).await.unwrap(),
        acceptance
    );
    assert_eq!(store.get_agent(&restored.id).await.unwrap(), Some(restored));
}
