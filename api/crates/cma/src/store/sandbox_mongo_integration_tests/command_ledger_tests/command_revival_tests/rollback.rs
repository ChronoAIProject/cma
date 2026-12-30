use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    RollbackCause, TimeoutPersistence,
};
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
    disable_commit_failpoint, lose_commit_acknowledgement,
};
use layer2_core::sandbox::agent_io::CommandFailure;
use layer2_core::sandbox::lifecycle::OpExecPhase;

pub(super) async fn assert_trigger_rollback(
    fixture: &Fixture,
    reviving: &Sandbox,
    trigger: &AdmittedAgentCommand,
    ambiguous_commit: Option<(&mongodb::Database, &str)>,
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

    let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
    let original = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    let phases = store.sandbox_phases("reviving");
    let ctx = if ambiguous_commit.is_some() {
        tokio::time::timeout(Duration::from_secs(20), async {
            while phases.server_time_ms().await.unwrap() < original.lease.lease_until_ms {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the original Revive claim must expire");
        let claim = phases
            .claim_expired_operation(&original, "successor-member", original.owner_epoch + 1)
            .await
            .unwrap();
        let Confirmed::Applied(ctx) = claim else {
            panic!("the successor must acquire the expired Revive: {claim:?}");
        };
        ctx
    } else {
        store
            .replace_reopen_fixture_owner(reviving, &original.lease)
            .await;
        store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap()
    };
    assert_eq!(ctx.lease.op_id, original.lease.op_id);
    assert_eq!(ctx.lease.originating_fence(), original.lease.op_fence);
    assert_eq!(ctx.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(ctx.lease.deadline_at_ms, original.lease.deadline_at_ms);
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
        }
    };

    let mut stale = original;
    stale.lease.phase = OpExecPhase::FencingRollback;
    let before = fixture.documents().await;
    assert_eq!(publish(stale).await.unwrap(), Confirmed::StaleFence);
    assert_eq!(fixture.documents().await, before);
    assert_eq!(
        store
            .model_budget
            .find_one(doc! {"_id": &hold_key})
            .await
            .unwrap(),
        Some(hold)
    );

    if let Some((admin, app_name)) = ambiguous_commit {
        let prior_entries = lose_commit_acknowledgement(admin, app_name).await;
        let result = publish(rollback.clone()).await;
        assert!(disable_commit_failpoint(admin).await > prior_entries);
        assert_eq!(result.unwrap(), Confirmed::Replayed(()));
    } else {
        assert_eq!(
            publish(rollback.clone()).await.unwrap(),
            Confirmed::Applied(())
        );
    }
    let (parent, command, events) = fixture.documents().await;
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
    let [terminal] = events.strip_prefix(before.2.as_slice()).unwrap() else {
        panic!("expected exactly one Revive terminal event");
    };
    assert_eq!(
        terminal.kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Reviving,
            to: SandboxStatus::Paused,
        }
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
    assert_eq!(publish(rollback).await.unwrap(), Confirmed::Replayed(()));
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
