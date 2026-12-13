use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{prepare_control, scoped_receiver, ReceiverEffect};
use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::sandbox::agent_worker::{ScheduleOutcome, WorkerFailure};
use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{AgentPlacementTarget, OwnershipCoordinator, ScopedCandidate};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL};
use layer2_core::sandbox::{AgentLogEntry, TypedFailure};
use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass};
use mongodb::bson::{doc, DateTime, Document};

mod sibling;

fn hold_routing(coordinator: &Arc<OwnershipCoordinator>) -> DispatchRouting {
    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    let membership = coordinator.subscribe_membership().borrow().clone();
    router
        .replace_membership(&membership, tokio::time::Instant::now())
        .unwrap();
    DispatchRouting::new(coordinator.clone(), router)
}

fn hold_candidate(routing: &DispatchRouting, agent: &Agent) -> ScopedCandidate<AgentId> {
    let placement = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = placement.work_scope().unwrap();
    ScopedCandidate {
        id: agent.id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
        placement_revision: scope.placement_revision,
    }
}

pub(super) async fn startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover(
) {
    retained_attachment_survives_startup_hold().await;
    for (kind, effect) in [
        (MajorOpKind::StopAgent, ReceiverEffect::Stop),
        (MajorOpKind::DeleteAgent, ReceiverEffect::Purge),
        (MajorOpKind::StartAgent, ReceiverEffect::Open),
    ] {
        let (fixture, receiver) = scoped_receiver().await;
        let h = &fixture.harness;
        let (initial, admitted) = if kind == MajorOpKind::StartAgent {
            configure_funding(&fixture.database, &h.workspace.owner).await;
            h.backend.record_receiver_observations();
            let agent = h
                .admit_with_first_message(
                    "runtime-startup-hold",
                    Vec::new(),
                    Some("Run after Ready"),
                )
                .await;
            assert!(agent.work.resolved_skills.is_none());
            let lease = fixture.lease(&agent.id).await;
            assert_eq!(lease.op_kind, MajorOpKind::StartAgent);
            (agent, lease)
        } else {
            prepare_control(&fixture, "runtime-startup-hold", kind).await
        };
        let commands = fixture.database.collection::<Document>("agent_commands");
        let command_filter = doc! {"agent_id": initial.id.as_str()};
        let held_command = if kind == MajorOpKind::StartAgent {
            let command = commands
                .find_one(command_filter.clone())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(command.get_str("status").unwrap(), "pending_startup");
            Some(command)
        } else {
            None
        };
        let original_tail = h
            .store
            .agent_log_entry(&initial.id, initial.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        let original_digest =
            MongoSandboxStore::agent_control_retry_tail_digest(&original_tail).unwrap();
        let mut control_marker = None;
        let initial_calls = receiver.count(effect);
        let mut previous_fence = None;
        // StartAgent can retry until its original 60-second deadline. The
        // Stop and Delete regressions still exercise their full pacing policy.
        let delays: &[i64] = if kind == MajorOpKind::StartAgent {
            &[30, 60]
        } else {
            &[30, 60, 120, 240, 300, 300]
        };
        for (attempt, &delay) in delays.iter().enumerate() {
            fixture.coordinator.maintain().await.unwrap();
            let candidate = fixture.candidate(&initial.id).await;
            receiver.refuse(effect, startup_hold());
            let began = DateTime::now().timestamp_millis();
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
            let ended = DateTime::now().timestamp_millis();
            let held = h.stored(&initial.id).await;
            let lease = fixture.lease(&initial.id).await;
            assert_eq!(held.status, initial.status);
            assert_eq!(held.work.receipts, initial.work.receipts);
            assert_eq!(held.work.cleanup_debt, initial.work.cleanup_debt);
            if kind == MajorOpKind::StartAgent {
                assert_eq!(held.work.resolved_skills.as_deref(), Some([].as_slice()));
            } else {
                assert_eq!(held.work.resolved_skills, initial.work.resolved_skills);
            }
            assert_eq!(held.failure, initial.failure);
            assert_eq!(held.requested_stop_reason, initial.requested_stop_reason);
            assert_eq!(held.stopped_at, initial.stopped_at);
            assert_eq!(held.deleted_at, initial.deleted_at);
            let mut conversation = initial.conversation.clone();
            conversation.last_seq = held.conversation.last_seq;
            assert_eq!(held.conversation, conversation);
            assert_eq!(held.work.attempts, attempt as u32 + 1);
            assert_eq!(lease.op_kind, kind);
            assert_eq!(lease.op_id, admitted.op_id);
            assert_eq!(lease.originating_fence(), admitted.originating_fence());
            assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(lease.phase, OpExecPhase::Executing);
            assert!(previous_fence.is_none_or(|prior| lease.op_fence > prior));
            previous_fence = Some(lease.op_fence);
            let ready_at = DateTime::parse_rfc3339_str(&held.work.ready_at).unwrap();
            if kind == MajorOpKind::StartAgent {
                let delay_ms = delay * 1_000;
                let deadline = admitted.deadline_at_ms;
                let earliest = (began + delay_ms).min(deadline);
                let latest = (ended + delay_ms).min(deadline);
                assert!(
                    (earliest..=latest).contains(&ready_at.timestamp_millis()),
                    "startup retry due at {ready_at} outside {earliest}..={latest} ms"
                );
                assert_eq!(
                    commands
                        .find_one(command_filter.clone())
                        .await
                        .unwrap()
                        .as_ref(),
                    held_command.as_ref()
                );
                assert!(h.backend.prompt_acceptances().is_empty());
                assert_eq!(held.conversation.last_seq, original_tail.seq + 1);
                let marker = h
                    .store
                    .agent_log_entry(&held.id, held.conversation.last_seq)
                    .await
                    .unwrap()
                    .unwrap();
                assert!(matches!(
                    marker.kind,
                    AgentLogKind::LifecycleCapacityExhausted { failure }
                        if failure.class == AGENT_RUNTIME_STARTUP_HOLD
                            && failure.detail == AGENT_RUNTIME_STARTUP_HOLD_DETAIL
                ));
            } else {
                let updated_at = DateTime::parse_rfc3339_str(&held.updated_at)
                    .unwrap()
                    .to_system_time();
                assert_eq!(
                    ready_at.to_system_time(),
                    updated_at + Duration::from_secs(u64::try_from(delay).unwrap())
                );
                let row = fixture.row(&initial.id).await;
                let retry = row.get_document("agent_control_retry").unwrap();
                assert_eq!(retry.get_str("operation_id").unwrap(), admitted.op_id);
                assert_eq!(
                    retry.get_i64("attempts").unwrap(),
                    i64::from(held.work.attempts)
                );
                assert_eq!(
                    retry.get_str("failure_class").unwrap(),
                    AGENT_RUNTIME_STARTUP_HOLD
                );
                let (prior_tail, prior_digest) = control_marker
                    .as_ref()
                    .map_or((&original_tail, &original_digest), |(entry, digest)| {
                        (entry, digest)
                    });
                assert_eq!(
                    retry.get_i64("tail_seq").unwrap(),
                    i64::try_from(prior_tail.seq).unwrap()
                );
                assert_eq!(
                    retry.get_binary_generic("tail_digest").unwrap(),
                    &prior_digest.bytes
                );
                let (marker, digest) = control_marker.get_or_insert_with(|| {
                    let marker = AgentLogEntry {
                        agent_id: initial.id.clone(),
                        seq: original_tail.seq + 1,
                        appended_at: held.updated_at.clone(),
                        kind: AgentLogKind::ControlOperationFailed {
                            op_kind: kind,
                            op_id: admitted.op_id.clone(),
                            originating_fence: admitted.originating_fence(),
                            failure: TypedFailure {
                                class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                                detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
                            },
                        },
                    };
                    let digest =
                        MongoSandboxStore::agent_control_retry_tail_digest(&marker).unwrap();
                    (marker, digest)
                });
                assert_eq!(held.conversation.last_seq, marker.seq);
                assert_eq!(
                    h.store
                        .agent_log_entry(&held.id, marker.seq)
                        .await
                        .unwrap()
                        .as_ref(),
                    Some(&*marker)
                );
                assert_eq!(
                    retry.get_i64("published_tail_seq").unwrap(),
                    i64::try_from(marker.seq).unwrap()
                );
                assert_eq!(
                    retry.get_binary_generic("published_tail_digest").unwrap(),
                    &digest.bytes
                );
            }
            assert_eq!(
                h.store
                    .agent_log_entry(&held.id, original_tail.seq)
                    .await
                    .unwrap()
                    .as_ref(),
                Some(&original_tail)
            );
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
            assert_eq!(receiver.count(effect), initial_calls + attempt + 1);
            if kind == MajorOpKind::StartAgent && attempt + 1 == delays.len() {
                assert_eq!(ready_at.timestamp_millis(), admitted.deadline_at_ms);
                let marker = fixture.row(&held.id).await;
                let hold = marker.get_document("startup_runtime_hold").unwrap();
                assert!(hold.get_i64("retry_not_before_ms").unwrap() > admitted.deadline_at_ms);
                let purges = receiver.count(ReceiverEffect::Purge);
                make_retry_due(&fixture, &held, &lease, true).await;
                assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
                assert_eq!(
                    receiver.count(ReceiverEffect::Open),
                    initial_calls + delays.len()
                );
                assert_eq!(receiver.count(ReceiverEffect::Purge), purges + 1);
                let failed = h.stored(&held.id).await;
                assert_eq!(failed.status, AgentStatus::Failed);
                assert_eq!(failed.work.resolved_skills, held.work.resolved_skills);
                assert!(h.backend.prompt_acceptances().is_empty());
                assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
                assert_eq!(
                    receiver.count(ReceiverEffect::Open),
                    initial_calls + delays.len()
                );
            } else {
                make_retry_due(&fixture, &held, &lease, false).await;
            }
        }
        fixture.database.drop().await.unwrap();
    }
}

pub(super) fn startup_hold() -> AdapterError {
    AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
        RuntimeStartupFailureClass::ExitedBeforeServing,
        3,
    ))
}

async fn retained_attachment_survives_startup_hold() {
    let (scope, receiver) = scoped_receiver().await;
    let fixture = RetainedConnectionFixture::from_scope(scope);
    let ready = fixture.ready("retained-startup-hold").await;
    let scope = &fixture.scope;
    let harness = &scope.harness;
    let target = Harness::target(&ready);
    assert!(harness.registry.target_is_attached(&target));
    assert_eq!(fixture.reconcile().await.unwrap(), 0);
    let owner = scope
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: ready.id.clone(),
            sandbox_id: ready.sandbox_id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    harness.registry.detach_owner(&owner.token);
    let before = scope.row(&ready.id).await;
    let original_runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    let opens = receiver.count(ReceiverEffect::Open);
    let attaches = receiver.count(ReceiverEffect::Attach);

    receiver.refuse(ReceiverEffect::Attach, startup_hold());
    let result = fixture.reconcile().await;
    assert!(!matches!(result, Ok(count) if count > 0));
    assert_eq!(receiver.count(ReceiverEffect::Attach), attaches + 1);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(scope.row(&ready.id).await, before);

    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(harness.registry.resolve(&target).is_some());
    assert_eq!(receiver.count(ReceiverEffect::Attach), attaches + 2);
    assert_eq!(receiver.count(ReceiverEffect::Open), opens);
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        original_runtime
    );
    assert_eq!(scope.row(&ready.id).await, before);
    scope.database.drop().await.unwrap();
}

pub(super) async fn make_retry_due(
    fixture: &ScopedDeleteFixture,
    held: &Agent,
    lease: &ActiveOpLease,
    at_deadline: bool,
) {
    // Discovery compares against the worker clock, while the fenced claim
    // checks Mongo's $$NOW. Make the simulated expiry due on both clocks.
    let now = doc! {"$min": ["$$NOW", DateTime::now()]};
    let due = doc! {"$dateToString": {"date": now.clone(), "format": "%Y-%m-%dT%H:%M:%SZ"}};
    let expired = doc! {"$subtract": [{"$toLong": now}, 1_i64]};
    let mut fields = doc! {
        "work_ready_at": &due,
        "record.work.ready_at": &due,
        "op_lease.lease_until_ms": expired.clone(),
    };
    if at_deadline {
        fields.insert("op_lease.deadline_at_ms", expired);
    }
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {
                "_id": held.id.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                "op_lease.lease_until_ms": lease.lease_until_ms,
                "work_ready_at": &held.work.ready_at,
            },
            vec![doc! {"$set": fields}],
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
}

#[tokio::test]
async fn startup_hold_keeps_larger_bases_and_optional_policy_delays() {
    use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryFailure};

    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut observed = h.admit("startup-hold-policy", Vec::new()).await;
    let failure = WorkerFailure::retryable(
        AGENT_RUNTIME_STARTUP_HOLD,
        AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
    );
    // Stop uses the maintenance budget. Retained attachment uses the
    // interactive budget after the Agent has reached Ready.
    for status in [
        AgentStatus::Starting,
        AgentStatus::Stopping,
        AgentStatus::Ready,
    ] {
        observed.status = status;
        for enabled in [false, true] {
            let worker = super::work_retry_policy_tests::worker(&h, "startup-base", enabled);
            for base in [1, 60, 600] {
                for attempt in 0..14 {
                    observed.work.attempts = attempt;
                    let floor = Duration::from_secs(
                        (base.max(30) * (1_u64 << attempt.min(4))).min(base.max(300)),
                    );
                    let expected = if enabled {
                        floor.max(
                            work_retry_policy(
                                crate::sandbox::work_retry::agent_class(status),
                                WorkRetryFailure::Transient,
                                attempt,
                                Duration::from_secs(base),
                            )
                            .delay,
                        )
                    } else {
                        floor
                    };
                    let decision =
                        worker.retry_decision(&observed, &failure, Duration::from_secs(base));
                    assert_eq!(decision.delay, expected);
                }
            }
        }
    }
}
