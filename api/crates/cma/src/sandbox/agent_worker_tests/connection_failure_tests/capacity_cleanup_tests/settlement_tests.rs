use super::direct_retry_tests::{make_retry_due, pending_stop};
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::ScopedDeleteFixture;
use crate::sandbox::agent_worker_tests::connection_contention_tests::with_heartbeat;
use crate::sandbox::agent_worker_tests::connection_recovery_cases::RetainedConnectionFixture;
use crate::sandbox::agent_worker_tests::ledger_hold_tests::{self as hold, ReceiverEffect};
use crate::sandbox::agent_worker_tests::{
    sdk_conformance_tests::command_worker_for_startup,
    startup_failure_tests::pending_startup_command,
};
use cma_core_store::agent_command_store::AgentCommandStore as _;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::agent_io::AgentResponseStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::hosted::HostedMutation;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_history_working_reconnect_preserves_dispatched_input_and_active_turn() {
    let (scope, receiver) = hold::scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let scope = &fixture.scope;
    let h = &scope.harness;
    h.backend.record_receiver_observations();
    let (agent, command) = pending_startup_command(scope, "capacity-working").await;
    let candidate = scope.candidate(&agent.id).await;
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let authority = scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let worker = command_worker_for_startup(h, "capacity-working-command").await;
    authority
        .run(worker.run_scheduled(&command))
        .await
        .unwrap()
        .unwrap();
    let current = h.stored(&agent.id).await;
    assert_eq!(current.status, AgentStatus::Working);
    assert!(current.conversation.active_turn.is_some());
    let dispatched = h.store.get_command(&command).await.unwrap().unwrap();
    assert!(dispatched.work.lease.is_none());
    assert!(dispatched.work.dispatch.is_some());
    assert_eq!(h.backend.prompt_acceptances().len(), 1);
    let full = crate::store::fill_agent_capacity_fixture(&h.store, current, false).await;
    let fence = fixture.settled_fence(&agent.id).await;
    let target = Harness::target(&full);
    let attachment = h.registry.published_attachment(&target).unwrap();
    h.registry.connection_ended(attachment.identity()).await;
    assert!(h.registry.resolve(&target).is_none());
    let requests = receiver.mutations().len();
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert_eq!(receiver.mutations().len(), requests);
    assert_eq!(h.backend.prompt_acceptances().len(), 1);
    assert_eq!(h.stored(&agent.id).await, full);
    assert_eq!(fixture.settled_fence(&agent.id).await, fence);
    let reopened = reopen(scope.database.name()).await;
    assert_eq!(reopened.get_agent(&agent.id).await.unwrap(), Some(full));
    assert_eq!(
        reopened.get_command(&command).await.unwrap(),
        Some(dispatched)
    );
    scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_history_startup_settles_without_discarding_effect_intent_or_sending_input() {
    for bytes in [false, true] {
        let (scope, receiver) = hold::scoped_receiver().await;
        let h = &scope.harness;
        let (agent, command) = pending_startup_command(&scope, "capacity-startup").await;
        let admitted = scope.lease(&agent.id).await;
        let original_command = h.store.get_command(&command).await.unwrap().unwrap();
        let full = crate::store::fill_agent_capacity_fixture(&h.store, agent, bytes).await;
        let candidate = scope.candidate(&full.id).await;

        // The receiver establishes the native Open and the full log refuses
        // Ready publication. Neither receipt loss nor capacity may send input.
        h.backend.record_receiver_observations();
        let error = scope
            .try_run(&candidate)
            .await
            .unwrap_err()
            .into_compatibility();
        assert_eq!(
            error,
            SandboxStoreError::Corrupt(SandboxStoreError::AgentLogCapacityExceeded.to_string(),)
        );
        assert_eq!(receiver.count(ReceiverEffect::Open), 1);
        let pending = h.stored(&full.id).await;
        assert_eq!(pending.status, AgentStatus::Starting);
        assert_eq!(pending.conversation, full.conversation);
        let commands = scope.database.collection::<Document>("agent_commands");
        assert!(commands
            .find_one(doc! {"_id":command.as_str(),"status":"pending_startup"})
            .await
            .unwrap()
            .is_some());
        assert!(pending.stopped_at.is_none());
        assert!(pending.deleted_at.is_none());
        assert!(h.backend.prompt_acceptances().is_empty());
        let row = scope.row(&full.id).await;
        assert!(row.contains_key("startup_open_payload"));
        assert!(!row.contains_key("startup_ready_receipt"));
        let lease = scope.lease(&full.id).await;
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        let reopened = reopen(scope.database.name()).await;
        assert_eq!(reopened.get_agent(&full.id).await.unwrap(), Some(pending));
        let pending_command = reopened.get_command(&command).await.unwrap().unwrap();
        assert_eq!(pending_command.status, AgentResponseStatus::Queued);
        assert_eq!(pending_command, original_command);
        scope.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_history_reconnect_settles_before_lease_expiry_and_retains_native_home() {
    reconnect_case(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn byte_exhausted_reconnect_settles_before_lease_expiry_and_retains_native_home() {
    reconnect_case(true).await;
}

async fn reconnect_case(bytes: bool) {
    let (scope, receiver) = hold::scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let scope = &fixture.scope;
    let h = &scope.harness;
    h.backend.record_receiver_observations();
    let (agent, command) = pending_startup_command(scope, "capacity-reconnect").await;
    let candidate = scope.candidate(&agent.id).await;
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = h.stored(&agent.id).await;
    let full = crate::store::fill_agent_capacity_fixture(&h.store, ready, bytes).await;
    let target = Harness::target(&full);
    let fence = fixture.settled_fence(&agent.id).await;
    let attachment = h.registry.published_attachment(&target).unwrap();
    h.registry.connection_ended(attachment.identity()).await;
    assert!(h.registry.resolve(&target).is_none());
    assert_eq!(receiver.count(ReceiverEffect::Attach), 1);
    let before = receiver.mutations().len();
    let started = std::time::Instant::now();
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(started.elapsed() < Duration::from_secs(30));
    assert!(h.registry.resolve(&target).is_some());
    assert_eq!(h.stored(&agent.id).await, full);
    assert_eq!(fixture.settled_fence(&agent.id).await, fence);
    assert!(full.operation_lease().is_none());
    let queued = h.store.get_command(&command).await.unwrap().unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert!(h.backend.prompt_acceptances().is_empty());
    assert_eq!(receiver.count(ReceiverEffect::Attach), 2);
    assert_eq!(receiver.mutations().len(), before);
    let snapshot = h.backend.snapshot(&h.runtime).await.unwrap();
    assert!(snapshot
        .homes
        .contains_key(&AgentSlot::new(agent.id.as_str())));
    let reopened = reopen(scope.database.name()).await;
    assert_eq!(
        reopened.get_agent(&agent.id).await.unwrap(),
        Some(full.clone())
    );
    assert_eq!(reopened.get_command(&command).await.unwrap(), Some(queued));
    let tail = reopened
        .agent_log(&agent.id, full.conversation.last_seq - 1, 20)
        .await
        .unwrap();
    assert_eq!(tail.len(), 1);
    assert!(matches!(
        tail[0].kind,
        AgentLogKind::ToolOutputReported { .. }
    ));
    scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn full_history_close_failure_releases_lease_and_retries_original_effect() {
    let (scope, receiver) = hold::scoped_receiver().await;
    with_heartbeat(&scope.coordinator, retry_close(&scope, &receiver)).await;
    scope.database.drop().await.unwrap();
}

async fn retry_close(scope: &ScopedDeleteFixture, receiver: &hold::ReceiverBackend) {
    let h = &scope.harness;
    let stopping = pending_stop(scope, "capacity-close-retry").await;
    let full = crate::store::fill_agent_capacity_fixture(&h.store, stopping, false).await;
    let candidate = scope.candidate(&full.id).await;
    let original = scope.lease(&full.id).await;
    let before = receiver.mutations().len();

    receiver.lose_reply(ReceiverEffect::Stop);
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let retry = h.stored(&full.id).await;
    assert_eq!(retry.status, AgentStatus::Stopping);
    assert_eq!(retry.work.attempts, 1);
    assert_capacity_retry(&full, &retry);
    assert_capacity_marker(&h.store, &retry).await;
    assert!(!h.store.has_owner_stop_receipt(&retry).await.unwrap());
    assert!(retry.stopped_at.is_none());
    // A full-log audit may finish after the one-second retry becomes due.
    let updated = mongodb::bson::DateTime::parse_rfc3339_str(&retry.updated_at)
        .unwrap()
        .to_system_time();
    assert_eq!(hold::due(&retry), updated + Duration::from_secs(1));
    let snapshot = DispatchRouting::fixture()
        .snapshot(tokio::time::Instant::now())
        .unwrap();
    let early = h
        .store
        .due_scoped_agent_controls(
            &snapshot.work_scope().unwrap(),
            updated,
            8,
            &Default::default(),
        )
        .await
        .unwrap();
    assert!(early.iter().all(|row| row.id != retry.id));
    make_retry_due(scope, &full.id).await;
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = h.stored(&full.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.work.attempts, 0);
    assert!(h.store.has_owner_stop_receipt(&stopped).await.unwrap());
    assert_eq!(scope.run(&candidate).await, ScheduleOutcome::Idle);
    let requests = receiver.mutations();
    let [first @ HostedMutation::Stop(_), second @ HostedMutation::Stop(_)] = &requests[before..]
    else {
        panic!("expected exactly two numbered Stop requests");
    };
    let (first_fence, first_key, first_origin) = hold::request_identity(first);
    let (second_fence, second_key, second_origin) = hold::request_identity(second);
    assert!(second_fence > first_fence);
    assert_eq!(second_key, first_key);
    assert_eq!(second_origin, first_origin);
    assert!(first_fence >= original.op_fence);
    let history = h
        .store
        .agent_log(&full.id, full.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
            .count(),
        1
    );
}

async fn reopen(database: &str) -> MongoSandboxStore {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    MongoSandboxStore::open(&client, database).await.unwrap()
}
