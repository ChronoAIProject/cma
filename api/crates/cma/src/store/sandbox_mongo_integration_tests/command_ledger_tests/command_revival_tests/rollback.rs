use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    RollbackCause, TimeoutPersistence,
};
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::OpExecPhase;

pub(super) async fn assert_trigger_rollback(
    fixture: &Fixture,
    reviving: &Sandbox,
    trigger: &AdmittedAgentCommand,
) {
    let store = &fixture.store;
    let command_id = &trigger.receipt.envelope.command_id;
    let interrupted = trigger.status == AgentResponseStatus::Cancelled;
    let hold_key = format!("command:{command_id}");
    let hold = store
        .model_budget
        .find_one(doc! {"_id": &hold_key})
        .await
        .unwrap()
        .unwrap();
    let mut settled_hold = hold.clone();
    let reservation = settled_hold
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("reservation")
        .unwrap();
    assert_eq!(reservation.get_bool("settled").unwrap(), interrupted);
    assert!(reservation.get_i64("reserved_units").unwrap() > 0);
    reservation.insert("settled", true);
    if !interrupted {
        assert_eq!(
            store
                .reject_unclaimed_command(
                    command_id,
                    trigger.revision,
                    CommandFailureCode::AuthorityRevoked,
                    layer2_core::now_rfc3339(),
                )
                .await,
            Err(CommandLedgerError::StaleClaim),
        );
    }

    let original = reviving.in_flight_operation().unwrap();
    store.replace_reopen_fixture_owner(reviving, original).await;
    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let ctx = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_id, original.op_id);
    assert_eq!(ctx.lease.originating_fence(), original.op_fence);
    assert!(ctx.lease.op_fence > original.op_fence);
    let phases = store.sandbox_phases("reviving");
    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        phases
            .mark_fencing_rollback(&ctx, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause),
    );
    let rollback = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
    let custody = MongoSandboxStore::retained_revive_fixture_custody(
        &store.client,
        &store.sandboxes.namespace().db,
    )
    .await;
    let at = layer2_core::now_rfc3339();
    let failure = CommandFailure {
        code: CommandFailureCode::RuntimeUnavailable,
        at: at.clone(),
    };
    let fingerprint = "a".repeat(64);
    let publish = |ctx: OperationContext| {
        let custody = &custody;
        let fingerprint = &fingerprint;
        let failure = failure.clone();
        let at = &at;
        async move {
            let proof = QuiescenceProof::confirm(
                &ctx,
                QuiescenceEvidence::Allocation {
                    authority: QuiescenceAuthority {
                        action_key: ctx.quiescence_key().to_string(),
                        runtime_generation: ctx.runtime_generation,
                        owner_member: ctx.lease.owner_member.clone(),
                        owner_epoch: ctx.owner_epoch,
                    },
                    target: ctx.quiescence_target.clone(),
                    late_requests_fenced: true,
                    inventory_complete: true,
                    surviving_pods: 0,
                },
            )
            .expect("provider finality fixture must match the Revive operation");
            store
                .publish_rolled_back_revive(
                    custody,
                    &ctx,
                    (proof, cause),
                    failure,
                    fingerprint,
                    |current| {
                        let mut next = current.clone();
                        next.transition(SandboxStatus::Paused, at.clone(), None)
                            .unwrap();
                        next.validate().unwrap();
                        Ok(next)
                    },
                )
                .await
                .unwrap()
        }
    };

    let mut stale = ctx;
    stale.lease = original.clone();
    stale.lease.phase = OpExecPhase::FencingRollback;
    let before = fixture.documents().await;
    assert_eq!(publish(stale).await, Confirmed::StaleFence);
    assert_eq!(fixture.documents().await, before);
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .await
            .unwrap(),
        Some(hold)
    );

    assert_eq!(publish(rollback.clone()).await, Confirmed::Applied(()));
    let (parent, command, _) = fixture.documents().await;
    let parent = parent.unwrap();
    assert_eq!(parent.get_str("status").unwrap(), "paused");
    assert_eq!(
        parent
            .get_document("op_lease")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        i64::try_from(rollback.lease.op_fence).unwrap()
    );
    if interrupted {
        assert_eq!(command, before.1);
    } else {
        assert_eq!(
            command.unwrap().get_document("revive_operation").unwrap(),
            before.1.unwrap().get_document("revive_operation").unwrap()
        );
        let mut failed = trigger.clone();
        failed.revision += 1;
        failed.status = AgentResponseStatus::Failed;
        failed.work.failure = Some(failure.clone());
        assert_eq!(store.get_command(command_id).await.unwrap(), Some(failed));
    }
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .await
            .unwrap(),
        Some(settled_hold.clone())
    );

    let after = fixture.documents().await;
    assert_eq!(publish(rollback).await, Confirmed::Replayed(()));
    assert_eq!(fixture.documents().await, after);
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .await
            .unwrap(),
        Some(settled_hold)
    );
}
