use super::*;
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
    let admission = store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            parked.id.clone(),
            parked.owner.clone(),
            NOW.into(),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    assert!(matches!(
        admission,
        SandboxLifecycleCommandResult::Accepted(_)
    ));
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
    assert_eq!(
        store.publish_retained_revive_rollback(&predecessor, &proof, cause, source, &stopped, NOW),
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
    assert_eq!(store.get_sandbox(&parked.id).await.unwrap(), Some(paused));
    assert_eq!(
        store.sandbox_events(&parked.id, 0, 20).await.unwrap(),
        events
    );
}
