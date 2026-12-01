use super::direct_retry_tests::{make_retry_due, Fixture};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::admit_delete;
use crate::sandbox::agent_worker_tests::ledger_hold_tests::{self as hold, ReceiverEffect};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::hosted::HostedMutation;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn removal_failure_backoff_survives_restart_and_success_finishes_once() {
    removal_retry_case(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn full_history_removal_keeps_backoff_in_capacity_settlement() {
    removal_retry_case(true).await;
}

async fn removal_retry_case(full: bool) {
    let (scope, receiver) = hold::scoped_receiver().await;
    let initial = admit_delete(&scope, "removal-retry").await;
    let h = &scope.harness;
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    if full {
        fill_history(&client, scope.database.name(), h, &initial.id).await;
    }
    let initial = h.stored(&initial.id).await;
    let original = scope.lease(&initial.id).await;
    let candidate = scope.candidate(&initial.id).await;
    let routing = DispatchRouting::fixture();
    let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let work_scope = placement.work_scope().unwrap();
    for (index, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
        receiver.refuse(
            ReceiverEffect::Purge,
            AdapterError::Unavailable("synthetic purge refusal".into()),
        );
        scope.run(&candidate).await;
        let current = h.stored(&initial.id).await;
        let due = hold::due(&current);
        assert_eq!(current.work.attempts, index as u32 + 1);
        assert_eq!(current.status, AgentStatus::Deleting);
        assert_eq!(current.conversation, initial.conversation);
        assert_eq!(scope.lease(&initial.id).await.op_id, original.op_id);
        assert_eq!(
            due.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                - layer2_core::seconds_from_rfc3339(&current.updated_at).unwrap(),
            delay
        );

        let reopened = MongoSandboxStore::open(&client, scope.database.name())
            .await
            .unwrap();
        assert_eq!(
            reopened.get_agent(&initial.id).await.unwrap(),
            Some(current)
        );
        for (at, expected) in [(due - Duration::from_secs(1), false), (due, true)] {
            let rows = reopened
                .due_scoped_agent_controls(&work_scope, at, 8, &Default::default())
                .await
                .unwrap();
            assert_eq!(rows.iter().any(|row| row.id == initial.id), expected);
        }
        make_retry_due(&scope, &initial.id).await;
    }

    // Apply the purge, lose its reply, and require the same operation on retry.
    receiver.lose_reply(ReceiverEffect::Purge);
    scope.run(&candidate).await;
    let uncertain = h.stored(&initial.id).await;
    assert_eq!(uncertain.status, AgentStatus::Deleting);
    assert_eq!(
        uncertain.conversation.last_seq,
        initial.conversation.last_seq
    );
    assert!(!scope
        .row(&initial.id)
        .await
        .contains_key("agent_settled_operation"));
    make_retry_due(&scope, &initial.id).await;

    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = h.stored(&initial.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.attempts, 0);
    assert!(deleted.work.is_settled());
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Idle);
    let history = h
        .store
        .agent_log(&initial.id, initial.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|entry| entry.kind == AgentLogKind::Deleted)
            .count(),
        1
    );
    let row = scope.row(&initial.id).await;
    assert_eq!(
        row.get_document("agent_settled_operation")
            .unwrap()
            .get_str("operation_id")
            .unwrap(),
        original.op_id
    );
    let identities: Vec<_> = receiver
        .mutations()
        .iter()
        .filter(|mutation| matches!(mutation, HostedMutation::PurgeSlot(_)))
        .map(hold::request_identity)
        .collect();
    assert_eq!(identities.len(), 8);
    for pair in identities.windows(2) {
        assert!(pair[0].0 < pair[1].0);
        assert_eq!((&pair[0].1, &pair[0].2), (&pair[1].1, &pair[1].2));
    }
    scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn new_holder_retries_at_deadline_without_resetting_attempts() {
    let f = Fixture::new().await;
    let initial = admit_delete(&f.scope, "removal-takeover").await;
    let original = f.scope.lease(&initial.id).await;
    let mut previous_fence = 0;
    for (attempt, expected_delay) in [30, 60, 120, 240, 300].into_iter().enumerate() {
        let old = f.claim(&initial.id).await;
        assert!(old.lease.op_fence > previous_fence);
        previous_fence = old.lease.op_fence;
        assert_eq!(old.lease.originating_fence(), original.originating_fence());
        let store = MongoSandboxStore::open(&f.client, &f.name)
            .await
            .unwrap()
            .enable_agent_ownership(old.lease.owner_member.clone())
            .await
            .unwrap();
        assert_eq!(
            f.retry(&store, &old).await.unwrap(),
            cma_am_mongo_primitives::guarded::TransitionOutcome::Applied,
        );
        let current = f.scope.harness.stored(&initial.id).await;
        assert_eq!(current.work.attempts, attempt as u32 + 1);
        assert_eq!(
            layer2_core::seconds_from_rfc3339(&current.work.ready_at).unwrap()
                - layer2_core::seconds_from_rfc3339(&current.updated_at).unwrap(),
            expected_delay,
        );
        make_retry_due(&f.scope, &initial.id).await;
    }
    let candidate = f.scope.candidate(&initial.id).await;
    assert_eq!(f.scope.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = f.scope.harness.stored(&initial.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.attempts, 0);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn capacity_retry_still_rejects_a_gap_before_the_observed_tail() {
    let f = Fixture::new().await;
    let initial = f.pending(MajorOpKind::DeleteAgent).await;
    let claimed = f.claim(&initial.id).await;
    f.scope
        .database
        .collection::<Document>("agent_log")
        .delete_one(doc! {"agent_id":initial.id.as_str(),"seq":5_000_i64})
        .await
        .unwrap();
    let row = f.scope.row(&initial.id).await;
    assert_eq!(
        f.retry(&f.scope.harness.store, &claimed).await,
        Err(SandboxStoreError::SequenceConflict),
    );
    assert_eq!(f.scope.row(&initial.id).await, row);
    f.cleanup().await;
}
