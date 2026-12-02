use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker_tests::native_suspension_tests::backend::RetirementProbePause;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn quiescence_takeover_fences_stale_park_and_replays_lost_suspend_receipt() {
    let (fixture, admitted, workspace, mut now) = admitted_generation(Some(2)).await;
    let original = fixture.provider.backend.snapshot().await;
    fixture
        .provider
        .backend
        .nonexecuting
        .store(false, Ordering::SeqCst);
    for _ in 0..WORK_RETRY_EXTERNAL_BUDGET {
        fixture.step(&admitted.id, now, TARGET).await;
    }
    let (attempt, due) = fixture.retry_state(&admitted.id).await;
    assert_eq!(attempt, WORK_RETRY_EXTERNAL_BUDGET);
    let due = due.expect("the last refusal must schedule a retry") + Duration::from_millis(1);
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
    let incumbent = fixture.context(&admitted.id).await;
    let first_ctx = take_over(&fixture, &incumbent, "first-manager").await;
    let first_claim = fixture.stored(&admitted.id).await;
    assert_eq!(first_ctx.attempt, WORK_RETRY_EXTERNAL_BUDGET);
    let worker = fixture.worker_for(TARGET, "first-manager");

    let pause = Arc::new(RetirementProbePause::default());
    *fixture
        .provider
        .backend
        .nonexecuting_inspection_pause
        .lock()
        .unwrap() = Some(pause.clone());
    let settle = worker.quiesce_unpublished_runtime(
        &fixture.store,
        &first_ctx,
        first_claim,
        SystemTime::now(),
    );
    tokio::pin!(settle);
    tokio::select! {
        () = pause.entered.notified() => {}
        result = &mut settle => panic!("provider inspection did not wait: {result:?}"),
    }

    let successor = fixture.worker(TARGET);
    let winning_ctx = take_over(&fixture, &first_ctx, "fixture-member").await;
    let winning_claim = fixture.stored(&admitted.id).await;
    let winning_lease = &winning_ctx.lease;
    let first_lease = &first_ctx.lease;
    assert!(winning_lease.op_fence > first_lease.op_fence);
    assert_eq!(winning_lease.op_id, first_lease.op_id);
    assert_eq!(
        winning_lease.originating_fence(),
        first_lease.originating_fence()
    );
    assert_eq!(winning_lease.deadline_at_ms, first_lease.deadline_at_ms);
    pause.release.notify_one();
    assert!(matches!(settle.await, Err(PhaseBError::CustodyLost)));
    assert_eq!(fixture.stored(&admitted.id).await, winning_claim);

    let winner = winning_claim.clone();
    fixture
        .provider
        .backend
        .nonexecuting
        .store(true, Ordering::SeqCst);
    assert_eq!(provider_suspends(&fixture), 0);
    let takeover_at = SystemTime::now();
    successor
        .quiesce_unpublished_runtime(&fixture.store, &winning_ctx, winning_claim, takeover_at)
        .await
        .unwrap();
    let quiesced = fixture.stored(&admitted.id).await;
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

    fixture
        .provider
        .backend
        .lose_suspend
        .store(true, Ordering::SeqCst);
    now = now.max(stamp_time(&quiesced.work.ready_at));
    fixture.step(&admitted.id, now, TARGET).await;
    let awaiting_suspend_receipt = fixture.stored(&admitted.id).await;
    assert_same_recovery_operation(&quiesced, &awaiting_suspend_receipt, OpExecPhase::Executing);
    assert_eq!(
        awaiting_suspend_receipt.lifecycle.unpublished_recovery,
        quiesced.lifecycle.unpublished_recovery
    );
    assert_eq!(provider_suspends(&fixture), 1);
    let restored = fixture
        .drive(&admitted.id, SandboxStatus::Active, TARGET)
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
        .store
        .get_workspace(&workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered_workspace, workspace);
    let recovered = fixture.provider.backend.snapshot().await;
    assert_eq!(recovered.homes, original.homes);
    fixture.finish().await;
}

fn provider_suspends(fixture: &FencedNativeFixture) -> usize {
    fixture
        .provider
        .backend
        .calls
        .snapshot()
        .iter()
        .filter(|call| call.as_str() == "suspend")
        .count()
}

// Wait for the durable lease and retry to become due, then use the real
// same-resource successor transaction before resuming the old provider read.
async fn take_over(
    fixture: &FencedNativeFixture,
    previous: &OperationContext,
    member: &str,
) -> OperationContext {
    assert_eq!(previous.lease.phase, OpExecPhase::Executing);
    let expires = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(previous.lease.lease_until_ms).unwrap() + 1);
    let due = fixture
        .retry_at(&previous.sandbox_id)
        .await
        .map_or(expires, |retry| retry.max(expires));
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
    let result = fixture
        .store
        .sandbox_phases(SandboxStatus::Rotating.as_str())
        .claim_expired_operation(previous, member, previous.owner_epoch + 1)
        .await
        .unwrap();
    let Confirmed::Applied(next) = result else {
        panic!("expected numbered takeover, got {result:?}");
    };
    assert_eq!(fixture.context(&previous.sandbox_id).await, next);
    next
}
