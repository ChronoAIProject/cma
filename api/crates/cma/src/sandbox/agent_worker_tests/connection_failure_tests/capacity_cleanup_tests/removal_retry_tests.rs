use super::direct_retry_tests::{make_retry_due, Fixture};
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::admit_delete;
use crate::sandbox::agent_worker_tests::ledger_hold_tests::{self as hold, ReceiverEffect};
use crate::store::agent_ownership::MongoAgentOwnership;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, Member, OwnershipCoordinator, WorkScope, PROTOCOL_VERSION,
};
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
    let mut expected = initial.conversation.clone();
    expected.last_seq += 1;
    for (index, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
        scope.coordinator.maintain().await.unwrap();
        receiver.refuse(
            ReceiverEffect::Purge,
            AdapterError::Unavailable("synthetic purge refusal".into()),
        );
        scope.run(&candidate).await;
        let current = h.stored(&initial.id).await;
        let due = hold::due(&current);
        assert_eq!(current.work.attempts, index as u32 + 1);
        assert_eq!(current.status, AgentStatus::Deleting);
        assert_eq!(current.conversation, expected);
        if full {
            assert_capacity_marker(&h.store, &current).await;
        } else {
            let tail = h
                .store
                .agent_log_entry(&initial.id, expected.last_seq)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(tail.kind, AgentLogKind::ControlOperationFailed { op_id, .. } if op_id == original.op_id)
            );
        }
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
    assert_eq!(uncertain.conversation, expected);
    assert!(!scope
        .row(&initial.id)
        .await
        .contains_key("agent_delete_finality"));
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
    let candidate = f.scope.candidate(&initial.id).await;
    let target = AgentPlacementTarget {
        agent_id: initial.id.clone(),
        sandbox_id: initial.sandbox_id.clone(),
    };
    let ownership = Arc::new(MongoAgentOwnership::open(&f.client, &f.name).await.unwrap());
    let incumbent = f
        .scope
        .coordinator
        .acquire_target(&target)
        .await
        .unwrap()
        .unwrap();
    f.scope
        .coordinator
        .handoff(&incumbent, incumbent.revoke_transports())
        .await
        .unwrap();
    let mut at = hold::due(&initial);
    let mut previous_fence = 0;
    for (attempt, expected_delay) in [30, 60, 120, 240, 300].into_iter().enumerate() {
        let holder = format!("purge-retry-holder-{attempt}");
        let coordinator = OwnershipCoordinator::register(
            ownership.clone(),
            Member {
                instance_id: holder.clone(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://fixture.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        let authority = coordinator.acquire_target(&target).await.unwrap().unwrap();
        let scope = WorkScope {
            member_instance_id: &holder,
            protocol: PROTOCOL_VERSION,
            buckets: std::slice::from_ref(&candidate.shard_id),
            placement_revision: candidate.placement_revision,
        };
        let store = MongoSandboxStore::open(&f.client, &f.name)
            .await
            .unwrap()
            .enable_agent_ownership(holder.clone())
            .await
            .unwrap();
        assert!(authority
            .run(store.claim_scoped_agent_control(&scope, &candidate, at - Duration::from_secs(1),))
            .await
            .unwrap()
            .unwrap()
            .is_none());
        let (agent, _, _, _, lease, _, _) = authority
            .run(store.claim_scoped_agent_control(&scope, &candidate, at))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(lease.owner_member, holder);
        assert!(lease.op_fence > previous_fence);
        previous_fence = lease.op_fence;
        assert_eq!(lease.op_id, original.op_id);
        assert_eq!(lease.originating_fence(), original.originating_fence());
        let tail = store
            .agent_log_entry(&agent.id, agent.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            authority
                .run(store.retry_scoped_agent_control(
                    &agent,
                    &lease,
                    Some(&tail),
                    "agent_cleanup_receiver_unavailable",
                    Duration::from_secs(30),
                ))
                .await
                .unwrap()
                .unwrap(),
            TransitionOutcome::Applied,
        );
        let current = f.scope.harness.stored(&initial.id).await;
        assert_eq!(current.work.attempts, attempt as u32 + 1);
        assert_eq!(
            layer2_core::seconds_from_rfc3339(&current.work.ready_at).unwrap()
                - layer2_core::seconds_from_rfc3339(&current.updated_at).unwrap(),
            expected_delay,
        );
        at = hold::due(&current);
        hold::expire_custody_for_takeover(&f.scope, &current, &lease).await;
        coordinator
            .handoff(&authority, authority.revoke_transports())
            .await
            .unwrap();
    }
    make_retry_due(&f.scope, &initial.id).await;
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
