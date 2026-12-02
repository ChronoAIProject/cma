use super::*;
use crate::sandbox::worker_tests::native_suspension_tests::backend::RetirementProbePause;
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};

#[tokio::test]
async fn quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt() {
    let (fixture, admitted, workspace, mut now) = admitted_generation(Some(2)).await;
    let original = fixture.backend.snapshot().await;
    fixture.backend.nonexecuting.store(false, Ordering::SeqCst);
    let worker =
        fixture
            .harness
            .worker_with_runtime_image("first-manager", fixture.adapter(TARGET), TARGET);
    for _ in 0..WORK_RETRY_EXTERNAL_BUDGET {
        let scheduled = fixture.harness.stored(&admitted.id).await;
        now = now.max(stamp_time(&scheduled.work.ready_at));
        assert!(worker.run_one(&admitted.id, now).await.unwrap());
    }

    let scheduled = fixture.harness.stored(&admitted.id).await;
    now = now.max(stamp_time(&scheduled.work.ready_at));
    let incumbent = scheduled.in_flight_operation().unwrap();
    if incumbent.owner_member != "first-manager" {
        now = now.max(
            SystemTime::UNIX_EPOCH
                + Duration::from_millis(u64::try_from(incumbent.lease_until_ms).unwrap() + 1),
        );
    }
    let first_claim = claim_numbered_fixture(&fixture, scheduled, "first-manager", now).await;
    assert_eq!(first_claim.work.attempts, WORK_RETRY_EXTERNAL_BUDGET);

    let pause = Arc::new(RetirementProbePause::default());
    *fixture
        .backend
        .nonexecuting_inspection_pause
        .lock()
        .unwrap() = Some(pause.clone());
    let settle = worker.quiesce_numbered_fixture(&fixture.harness.store, &first_claim, now);
    tokio::pin!(settle);
    tokio::select! {
        () = pause.entered.notified() => {}
        result = &mut settle => panic!("provider inspection did not wait: {result:?}"),
    }

    let first_lease = first_claim.in_flight_operation().unwrap();
    let takeover_at = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(first_lease.lease_until_ms).unwrap() + 1);
    let successor = fixture.harness.worker_with_runtime_image(
        "second-manager",
        fixture.adapter(TARGET),
        TARGET,
    );
    let winning_claim =
        claim_numbered_fixture(&fixture, first_claim.clone(), "second-manager", takeover_at).await;
    let winning_lease = winning_claim.in_flight_operation().unwrap();
    assert!(winning_lease.op_fence > first_lease.op_fence);
    assert_eq!(winning_lease.op_id, first_lease.op_id);
    assert_eq!(
        winning_lease.originating_fence(),
        first_lease.originating_fence()
    );
    assert_eq!(winning_lease.deadline_at_ms, first_lease.deadline_at_ms);
    pause.release.notify_one();
    assert_eq!(settle.await, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.harness.stored(&admitted.id).await, winning_claim);

    let winner = winning_claim.clone();
    fixture.backend.nonexecuting.store(true, Ordering::SeqCst);
    assert_eq!(provider_suspends(&fixture), 0);
    successor
        .quiesce_numbered_fixture(&fixture.harness.store, &winning_claim, takeover_at)
        .await
        .unwrap();
    let quiesced = fixture.harness.stored(&admitted.id).await;
    assert_same_recovery_operation(&admitted, &quiesced, OpExecPhase::Executing);
    assert!(quiesced.runtime_update_request().unwrap().failure.is_none());
    assert!(quiesced.work.lease.is_none());
    assert_eq!(quiesced.lifecycle.home, admitted.lifecycle.home);
    assert_eq!(
        quiesced.lifecycle.suspended_runtime,
        admitted.lifecycle.suspended_runtime
    );
    assert_eq!(quiesced.operation_lease(), winner.operation_lease());
    now = takeover_at;
    let state = quiesced.lifecycle.unpublished_recovery.as_ref().unwrap();
    let admitted_state = admitted.lifecycle.unpublished_recovery.as_ref().unwrap();
    assert_eq!(state.proof, admitted_state.proof);
    let receipt = state.quiescence.as_ref().unwrap();
    assert_eq!(receipt.operation_id, admitted_state.operation_id);
    assert_eq!(
        receipt.provider_plan_sha256,
        admitted_state.proof.provider_plan_sha256
    );
    assert_eq!(receipt.home_identity, admitted_state.proof.home_identity);
    assert_eq!(receipt.conversations, admitted_state.proof.conversations);
    assert_eq!(provider_suspends(&fixture), 0);

    fixture.backend.lose_suspend.store(true, Ordering::SeqCst);
    now = now.max(stamp_time(&quiesced.work.ready_at));
    assert!(successor.run_one(&admitted.id, now).await.unwrap());
    let awaiting_suspend_receipt = fixture.harness.stored(&admitted.id).await;
    assert_same_recovery_operation(&quiesced, &awaiting_suspend_receipt, OpExecPhase::Executing);
    assert_eq!(
        awaiting_suspend_receipt.lifecycle.unpublished_recovery,
        quiesced.lifecycle.unpublished_recovery
    );
    assert_eq!(provider_suspends(&fixture), 1);
    let restored = fixture
        .drive(&admitted.id, &mut now, SandboxStatus::Active, TARGET)
        .await;
    assert_eq!(provider_suspends(&fixture), 1);
    assert_eq!(restored.lifecycle.home, admitted.lifecycle.home);
    assert_eq!(
        restored.runtime.as_ref().unwrap().runtime_id,
        admitted
            .lifecycle
            .suspended_runtime
            .as_ref()
            .unwrap()
            .runtime_id
    );
    assert_eq!(restored.runtime.unwrap().provision_generation, Some(3));
    let recovered_workspace = fixture
        .harness
        .store
        .get_workspace(&workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered_workspace, workspace);
    let recovered = fixture.backend.snapshot().await;
    assert_eq!(recovered.homes, original.homes);
}

fn provider_suspends(fixture: &Fixture) -> usize {
    fixture
        .backend
        .calls
        .snapshot()
        .iter()
        .filter(|call| call.as_str() == "suspend")
        .count()
}

// The in-memory fixture persists the model's numbered custody change using
// the exact current revision, independently of the production Mongo scheduler.
async fn claim_numbered_fixture(
    fixture: &Fixture,
    current: Sandbox,
    holder: &str,
    now: SystemTime,
) -> Sandbox {
    let now_ms = clock_ms(now);
    let lease = current.in_flight_operation().unwrap();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(now_ms < lease.deadline_at_ms);
    if lease.owner_member == holder && now_ms < lease.lease_until_ms {
        return current;
    }
    assert!(now_ms >= lease.lease_until_ms);
    let successor = if lease.owner_member == holder {
        lease.reacquire_expired(now_ms)
    } else {
        lease.take_over(holder.to_owned(), now_ms)
    }
    .unwrap();
    let revision = current.revision;
    let mut next = current;
    next.revision += 1;
    next.updated_at = rfc3339_at(now);
    next.hydrate_operation_lease(Some(successor));
    fixture
        .harness
        .store
        .save_sandbox(revision, next.clone())
        .await
        .unwrap();
    next
}

fn clock_ms(now: SystemTime) -> i64 {
    i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}
