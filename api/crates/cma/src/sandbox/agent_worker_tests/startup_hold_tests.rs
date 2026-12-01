use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::connection_recovery_cases::RetainedConnectionFixture;
use super::ledger_hold_tests::{prepare_control, scoped_receiver, ReceiverEffect};
use super::*;
use crate::sandbox::agent_worker::{ScheduleOutcome, WorkerFailure};
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL};
use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass};
use mongodb::bson::{doc, DateTime, Document};

mod sibling;

pub(super) async fn startup_hold_retries_keep_starting_and_cleanup_work_pending_across_worker_takeover(
) {
    retained_attachment_survives_startup_hold().await;
    for (kind, effect) in [
        (MajorOpKind::StopAgent, ReceiverEffect::Stop),
        (MajorOpKind::DeleteAgent, ReceiverEffect::Purge),
    ] {
        let (fixture, receiver) = scoped_receiver().await;
        let h = &fixture.harness;
        let (initial, admitted) = prepare_control(&fixture, "runtime-startup-hold", kind).await;
        let original_tail = h
            .store
            .agent_log_entry(&initial.id, initial.conversation.last_seq)
            .await
            .unwrap()
            .unwrap();
        let original_digest =
            MongoSandboxStore::agent_control_retry_tail_digest(&original_tail).unwrap();
        let initial_calls = receiver.count(effect);
        let mut previous_fence = None;
        for (attempt, delay) in [30, 60, 120, 240, 300, 300].into_iter().enumerate() {
            let candidate = fixture.candidate(&initial.id).await;
            receiver.refuse(effect, startup_hold());
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
            let held = h.stored(&initial.id).await;
            let lease = fixture.lease(&initial.id).await;
            assert_eq!(held.status, initial.status);
            assert_eq!(held.work.receipts, initial.work.receipts);
            assert_eq!(held.work.cleanup_debt, initial.work.cleanup_debt);
            assert_eq!(held.work.resolved_skills, initial.work.resolved_skills);
            assert_eq!(held.failure, initial.failure);
            assert_eq!(held.requested_stop_reason, initial.requested_stop_reason);
            assert_eq!(held.stopped_at, initial.stopped_at);
            assert_eq!(held.deleted_at, initial.deleted_at);
            assert_eq!(held.conversation, initial.conversation);
            assert_eq!(held.work.attempts, attempt as u32 + 1);
            assert_eq!(lease.op_kind, kind);
            assert_eq!(lease.op_id, admitted.op_id);
            assert_eq!(lease.originating_fence(), admitted.originating_fence());
            assert_eq!(lease.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(lease.phase, OpExecPhase::Executing);
            assert!(previous_fence.is_none_or(|prior| lease.op_fence > prior));
            previous_fence = Some(lease.op_fence);
            let ready_at = DateTime::parse_rfc3339_str(&held.work.ready_at).unwrap();
            let updated_at = DateTime::parse_rfc3339_str(&held.updated_at)
                .unwrap()
                .to_system_time();
            assert_eq!(
                ready_at.to_system_time(),
                updated_at + Duration::from_secs(u64::try_from(delay).unwrap())
            );
            assert_eq!(held.conversation.last_seq, original_tail.seq);
            let row = fixture.row(&initial.id).await;
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(retry.get_str("operation_id").unwrap(), admitted.op_id);
            assert_eq!(
                retry.get_i64("attempts").unwrap(),
                i64::from(held.work.attempts)
            );
            assert_eq!(
                retry.get_str("failure_class").unwrap(),
                "agent_cleanup_receiver_unavailable"
            );
            assert_eq!(
                retry.get_binary_generic("tail_digest").unwrap(),
                &original_digest.bytes
            );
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
            make_retry_due(&fixture, &held, &lease).await;
        }
        fixture.database.drop().await.unwrap();
    }
}

fn startup_hold() -> AdapterError {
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
    let target = Harness::<MongoSandboxStore>::target(&ready);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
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

async fn make_retry_due(fixture: &ScopedDeleteFixture, held: &Agent, lease: &ActiveOpLease) {
    // Advance this fixture to its next admission without moving the original
    // operation deadline or waiting through the real multi-minute backoff.
    let now = DateTime::now();
    let due = layer2_core::now_rfc3339();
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
            doc! {"$set": {
                "work_ready_at": &due,
                "record.work.ready_at": &due,
                "op_lease.lease_until_ms": now.timestamp_millis() - 1,
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
}

pub(super) async fn exercise_startup_hold_deadline() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::agent_worker::support::effects::AgentOperationClaim;
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::agent_log_segments::startup_failure::MongoAgentStartupCustody;
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::AgentWorkerStore as _;
    use mongodb::bson::{doc, DateTime, Document};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let mut fixture = Fixture::new(client.clone()).await;
    super::settings_replay_tests::install_mongo_worker(&mut fixture, client).await;
    let initial = fixture.admit("held-startup", Some("Run after Ready")).await;
    let command = fixture.command(&initial).await.unwrap();
    let admitted = fixture.admitted_lease(&initial.id).await;
    assert_eq!(admitted.op_kind, MajorOpKind::StartAgent);
    let admitted_at_ms = DateTime::now().timestamp_millis();
    assert!((58_000..=60_000).contains(&(admitted.deadline_at_ms - admitted_at_ms)));
    let rows = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": initial.id.as_str()};
    // Advance the fixture to the end of the admitted operation. Moving both
    // timestamps by the same amount retains the original 60-second budget.
    let deadline = admitted_at_ms + 10_000;
    let original_expiry = admitted.lease_until_ms - (admitted.deadline_at_ms - deadline);
    rows.update_one(
        filter.clone(),
        doc! {"$set": {
            "op_lease.deadline_at_ms": deadline, "op_lease.lease_until_ms": original_expiry,
        }},
    )
    .await
    .unwrap();
    let authority = fixture.authority(&initial).await;
    let shard_id = layer2_core::sandbox_shard_id(initial.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &authority.token.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: initial.id.clone(),
        sandbox_id: initial.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    let store = fixture.harness.store.clone();
    let claim = || async {
        authority
            .run(store.claim_in(&scope, &candidate, SystemTime::now(), None))
            .await
            .unwrap()
            .map_err(|error| error.store_error)
            .unwrap()
    };
    let first = claim().await.unwrap();
    let first_context = AgentOperationClaim::from_startup(first.clone())
        .unwrap()
        .context;
    let custody = MongoAgentStartupCustody::new(store.clone());
    let first_retry_at = DateTime::now().timestamp_millis() + 1_500;
    assert_eq!(
        authority
            .run(custody.schedule_startup_hold(&first, &first_context, first_retry_at, &|| true))
            .await
            .unwrap()
            .unwrap(),
        Confirmed::Applied(()),
    );
    let held = fixture.stored(&initial.id).await;
    assert_eq!(held.status, AgentStatus::Starting);
    assert_eq!(held.work.attempts, 1);
    assert_eq!(fixture.command(&initial).await.unwrap(), command);
    assert_eq!(
        held.conversation.last_seq,
        initial.conversation.last_seq + 1
    );
    assert_eq!(
        DateTime::parse_rfc3339_str(&held.work.ready_at)
            .unwrap()
            .timestamp_millis(),
        first_retry_at
    );
    assert!(claim().await.is_none());

    let recovered = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(recovered) = claim().await {
                break recovered;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the next worker claim becomes due");
    assert!(recovered.lease.op_fence > first.lease.op_fence);
    assert_eq!(recovered.lease.op_id, first.lease.op_id);
    assert_eq!(
        recovered.lease.originating_fence(),
        first.lease.originating_fence()
    );
    assert_eq!(recovered.lease.deadline_at_ms, deadline);
    assert_eq!(recovered.agent.revision, held.revision);
    assert_eq!(recovered.agent.work.ready_at, held.work.ready_at);
    assert_eq!(recovered.agent.work.attempts, held.work.attempts);
    assert_eq!(recovered.agent.conversation, held.conversation);
    let recovered_context = AgentOperationClaim::from_startup(recovered.clone())
        .unwrap()
        .context;
    let past_deadline = deadline + 60_000;
    assert_eq!(
        authority
            .run(custody.schedule_startup_hold(
                &recovered,
                &recovered_context,
                past_deadline,
                &|| true
            ))
            .await
            .unwrap()
            .unwrap(),
        Confirmed::Applied(()),
    );
    let parked = fixture.stored(&initial.id).await;
    assert_eq!(parked.work.attempts, 2);
    assert_eq!(parked.conversation.last_seq, held.conversation.last_seq);
    assert_eq!(
        DateTime::parse_rfc3339_str(&parked.work.ready_at)
            .unwrap()
            .timestamp_millis(),
        deadline
    );
    assert_eq!(fixture.command(&initial).await.unwrap(), command);
    let evidence = rows.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        evidence
            .get_document("startup_runtime_hold")
            .unwrap()
            .get_i64("retry_not_before_ms")
            .unwrap(),
        past_deadline
    );
    let logs = store
        .agent_log(&initial.id, initial.conversation.last_seq, 10)
        .await
        .unwrap();
    assert!(matches!(&logs[..], [entry] if matches!(
        &entry.kind, AgentLogKind::LifecycleCapacityExhausted { failure }
            if failure.class == AGENT_RUNTIME_STARTUP_HOLD
                && failure.detail == AGENT_RUNTIME_STARTUP_HOLD_DETAIL
    )));

    while DateTime::now().timestamp_millis() <= deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        authority
            .run(custody.schedule_startup_hold(
                &recovered,
                &recovered_context,
                past_deadline,
                &|| true,
            ))
            .await
            .unwrap()
            .unwrap(),
        Confirmed::Superseded
    );
    let before = fixture.open_calls();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.run_startup_if_due(&initial.id).await.is_none() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the expired operation becomes due for rollback");
    assert_eq!(
        fixture.open_calls(),
        before,
        "expired StartAgent never invokes Open"
    );
    assert_eq!(
        fixture.stored(&initial.id).await.status,
        AgentStatus::Failed
    );
    assert!(fixture.run_startup_if_due(&initial.id).await.is_none());
    fixture.database.drop().await.unwrap();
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
