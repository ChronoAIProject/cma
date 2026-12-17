use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;

use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::super::ledger_hold_tests::{request_identity, scoped_receiver, ReceiverEffect};
use super::super::startup_hold_tests::{make_retry_due, startup_hold};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn handoff_failure_preserves_custody_and_registered_revocation_code() {
    let fixture = ScopedDeleteFixture::new().await;
    let h = &fixture.harness;
    let agent = h.admit("handoff-after-stop", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let authority = fixture
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    authority.register_receiver(Arc::new(Receiver)).unwrap();
    h.store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let pending = fixture.lease(&agent.id).await;
    assert_eq!(pending.op_kind, MajorOpKind::StopAgent);
    let failure = fixture.try_run(&candidate).await.unwrap_err();
    assert_eq!(failure.observation.origin, Origin::Handoff);
    assert_eq!(
        failure.observation.cause_class,
        CauseClass::OwnershipUnavailable
    );
    assert_eq!(
        failure.observation.detail_code,
        DetailCode::ReceiverRevocationUnconfirmed
    );
    assert_eq!(failure.into_compatibility(), SandboxStoreError::Conflict);
    assert_eq!(
        fixture
            .coordinator
            .store
            .owner(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .token,
        authority.token
    );
    let stopped = h.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert!(h
        .backend
        .snapshot(&h.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn waiting_retry_publication_and_claim_loss_remain_successful_observed_results() {
    let (fixture, receiver) = scoped_receiver().await;
    let h = &fixture.harness;
    let agent = h.admit("observed-retry", vec![]).await;
    let admitted = fixture.lease(&agent.id).await;
    let candidate = fixture.candidate(&agent.id).await;
    receiver.refuse(ReceiverEffect::Open, startup_hold());
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert_eq!(
        fixture.try_run_attempt(&candidate, &attempt).await.unwrap(),
        ScheduleOutcome::Completed
    );
    let pending = h.stored(&agent.id).await;
    let lease = fixture.lease(&agent.id).await;
    assert_eq!(pending.work.attempts, 1);
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.conversation.conversation_id.is_none());
    assert_eq!(lease.op_id, admitted.op_id);
    assert_eq!(lease.originating_fence(), admitted.originating_fence());
    assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let held = fixture.row(&agent.id).await;
    let pinned = held.get_document("startup_open_payload").unwrap();
    let [open] = receiver
        .mutations()
        .try_into()
        .expect("one held Open attempt");
    let (write_fence, operation, digest) = request_identity(&open);
    assert_eq!(write_fence, lease.op_fence);
    assert_eq!(pinned.get_str("rt_op_id").unwrap(), operation);
    assert!(h
        .backend
        .snapshot(&h.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());

    let lost_claim = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert_eq!(
        fixture
            .try_run_attempt(&candidate, &lost_claim)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    assert_eq!(h.stored(&agent.id).await, pending);
    assert_eq!(fixture.lease(&agent.id).await, lease);
    assert_eq!(receiver.count(ReceiverEffect::Open), 1);

    make_retry_due(&fixture, &pending, &lease, false).await;
    let retry = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    assert_eq!(
        fixture.try_run_attempt(&candidate, &retry).await.unwrap(),
        ScheduleOutcome::Completed
    );
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let ready_row = fixture.row(&agent.id).await;
    let receipt = ready_row.get_document("startup_ready_receipt").unwrap();
    assert_eq!(receipt.get_str("operation_id").unwrap(), admitted.op_id);
    assert_eq!(receipt.get_str("open_request_sha256").unwrap(), digest);
    let [_, reopened] = receiver
        .mutations()
        .try_into()
        .expect("one original and one retry Open");
    let (retry_fence, retry_operation, retry_digest) = request_identity(&reopened);
    assert!(retry_fence > write_fence);
    assert_eq!(retry_operation, operation);
    assert_eq!(retry_digest, digest);
    assert_eq!(receiver.count(ReceiverEffect::Open), 2);
    assert_eq!(
        h.backend.snapshot(&h.runtime).await.unwrap().agents.len(),
        1
    );
    let attempt_ids = [&attempt, &lost_claim, &retry].map(LifecycleAttempt::id);
    assert_eq!(
        std::collections::BTreeSet::from(attempt_ids).len(),
        attempt_ids.len()
    );
    fixture.database.drop().await.unwrap();
}
