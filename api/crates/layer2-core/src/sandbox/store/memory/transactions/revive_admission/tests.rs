use super::*;
use crate::sandbox::lifecycle::OpExecPhase;
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::runtime_update_lifecycle_tests::pause;
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::SandboxReviveCause;

#[tokio::test]
async fn numbered_revive_admission_and_rollback_marker_survive_expired_takeover() {
    let store = InMemorySandboxStore::default();
    let mut parent = native();
    pause(&mut parent);
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let command = SandboxLifecycleCommand::revive(
        parent.id.clone(),
        parent.owner.clone(),
        NOW.into(),
        SandboxReviveCause::ExplicitRequest,
    );
    let SandboxLifecycleCommandResult::Accepted(first) = store
        .schedule_sandbox_lifecycle(command.clone())
        .await
        .unwrap()
    else {
        panic!("retained Revive was refused");
    };
    let admitted = store.numbered_revive_context(&parent.id).unwrap();
    assert_eq!(admitted.runtime_generation, 2);
    assert_eq!(
        admitted.quiescence_target,
        QuiescenceTarget::Allocation {
            allocation_id: parent.id.to_string(),
            claim: Some(ProviderObjectVersion {
                uid: "claim-uid".into(),
                resource_version: "1".into(),
            }),
            controller: None,
        }
    );
    assert_eq!(first.sandbox.in_flight_operation(), Some(&admitted.lease));
    assert_eq!(
        first.sandbox.lifecycle.runtime_provision,
        Some(SandboxRuntimeProvisionReservation {
            operation_id: admitted.lease.op_id.clone(),
            generation: 2,
        })
    );
    let SandboxLifecycleCommandResult::Accepted(replay) =
        store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("retained Revive replay was refused");
    };
    assert_eq!(replay.sandbox, first.sandbox);
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::CreateCredentialExpiry)),
        Err(SandboxStoreError::Conflict)
    );
    let mut wrong = admitted.clone();
    wrong.runtime_generation += 1;
    assert_eq!(
        store.mark_revive_fencing_rollback(&wrong, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::Superseded)
    );
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::Applied(RollbackCause::EffectRefused))
    );
    let expired = {
        let mut state = store.lock();
        let sandbox = state.sandboxes.get_mut(&parent.id).unwrap();
        sandbox.lifecycle.op_lease.as_mut().unwrap().lease_until_ms = store_clock_ms().unwrap() - 1;
        sandbox.clone()
    };
    let mut changed = expired.clone();
    changed.name.push('x');
    assert_eq!(
        store.claim_expired_revive(&changed, "successor").unwrap(),
        NumberedReviveClaim::Superseded
    );
    let NumberedReviveClaim::Applied(successor) =
        store.claim_expired_revive(&expired, "successor").unwrap()
    else {
        panic!("the exact expired Revive was refused");
    };
    assert_eq!(successor.op_fence, admitted.lease.op_fence + 1);
    assert_eq!(
        successor.originating_fence(),
        admitted.lease.originating_fence()
    );
    assert_eq!(successor.deadline_at_ms, admitted.lease.deadline_at_ms);
    assert_eq!(successor.op_id, admitted.lease.op_id);
    assert_eq!(successor.phase, OpExecPhase::FencingRollback);
    assert_eq!(
        store.mark_revive_fencing_rollback(&admitted, Some(RollbackCause::EffectRefused)),
        Ok(Confirmed::StaleFence)
    );
    let current = store.numbered_revive_context(&parent.id).unwrap();
    assert_eq!(current.quiescence_target, admitted.quiescence_target);
    assert_eq!(current.runtime_generation, admitted.runtime_generation);
    assert_eq!(current.lease, successor);
    assert_eq!(
        store.mark_revive_fencing_rollback(&current, Some(RollbackCause::Deadline)),
        Ok(Confirmed::Replayed(RollbackCause::EffectRefused))
    );
}
