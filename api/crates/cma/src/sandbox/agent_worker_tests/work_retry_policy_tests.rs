use super::super::agent_worker::{ScheduleOutcome, WorkerFailure};
use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::ledger_hold_tests::{
    prepare_control, request_identity, scoped_receiver, ReceiverEffect,
};
use super::*;
use crate::store::MongoSandboxStore;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_LEDGER_HOLD_DETAIL};
use layer2_core::sandbox::{AgentLogEntry, TypedFailure};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use mongodb::bson::{doc, Document};

pub(super) fn worker<S: FixtureStore>(
    h: &Harness<S>,
    holder: &str,
    enabled: bool,
) -> Arc<AgentWorker> {
    AgentWorker::new(
        AgentWorkerDependencies {
            store: h.store.clone(),
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        AgentWorkerConfig::new(holder, DEPLOYMENT_ID).with_work_retry_policy(enabled),
    )
}

fn failure() -> WorkerFailure {
    WorkerFailure::retryable("agent_runtime_unavailable", "dependency not yet available")
}

#[tokio::test]
async fn cleanup_retry_policy_survives_restart_and_keeps_parked_probe_delay() {
    for status in [AgentStatus::Stopping, AgentStatus::Deleting] {
        let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let mut saved = h.admit("maintenance-retry", Vec::new()).await;
        saved.status = status;
        let base = Duration::from_secs(30);
        for (attempt, delay) in [
            30, 60, 120, 240, 300, 300, 300, 300, 300, 300, 300, 300, 1800, 1800,
        ]
        .into_iter()
        .enumerate()
        {
            let restored: Agent =
                serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
            assert_eq!(restored, saved);
            let restarted = worker(&h, &format!("retry-holder-{attempt}"), true);
            let decision = restarted.retry_decision(&restored, &failure(), base);
            assert_eq!(decision.delay, Duration::from_secs(delay));
            assert_eq!(decision.parked, attempt >= 12);
            saved.work.attempts += 1;
        }
    }
}

#[tokio::test]
async fn disabled_retry_policy_retains_legacy_cleanup_and_interactive_intervals() {
    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut observed = h.admit("retry-policy-disabled", Vec::new()).await;
    let worker = worker(&h, "retry-policy-disabled", false);
    let base = Duration::from_secs(30);
    for status in [
        AgentStatus::Stopping,
        AgentStatus::Deleting,
        AgentStatus::Ready,
    ] {
        observed.status = status;
        for attempt in 0..14 {
            observed.work.attempts = attempt;
            let expected = if status == AgentStatus::Deleting {
                (30 * (1_u64 << attempt.min(4))).min(300)
            } else {
                30
            };
            let selection = worker.retry_decision(&observed, &failure(), base);
            assert_eq!(selection.delay, Duration::from_secs(expected));
            assert!(!selection.parked);
        }
    }
}

#[tokio::test]
async fn foreground_retries_keep_three_initial_intervals_and_never_park() {
    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut observed = h.admit("retry-policy-foreground", Vec::new()).await;
    let worker = worker(&h, "foreground", true);
    let base = Duration::from_secs(30);
    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        observed.status = status;
        for (attempt, delay) in [
            30, 30, 30, 60, 120, 240, 300, 300, 300, 300, 300, 300, 300, 300,
        ]
        .into_iter()
        .enumerate()
        {
            observed.work.attempts = u32::try_from(attempt).unwrap();
            let selection = worker.retry_decision(&observed, &failure(), base);
            assert_eq!(selection.delay, Duration::from_secs(delay));
            assert!(!selection.parked);
        }
    }
}

#[tokio::test]
async fn ledger_hold_keeps_legacy_floor_and_parks_only_maintenance() {
    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut agent = h.admit("ledger-hold", Vec::new()).await;
    let retry = worker(&h, "ledger", true);
    let failure = WorkerFailure::retryable(
        layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD,
        layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD_DETAIL,
    );
    for status in [AgentStatus::Stopping, AgentStatus::Ready] {
        agent.status = status;
        for attempt in 0..14 {
            agent.work.attempts = attempt;
            let parked = attempt >= 12 && status == AgentStatus::Stopping;
            let delay = if parked {
                1800
            } else {
                (30 * (1_u64 << attempt.min(4))).min(300)
            };
            // Ledger holds retain the 30-second floor even with a shorter base.
            let decision = retry.retry_decision(&agent, &failure, Duration::from_secs(1));
            assert_eq!(decision.delay, Duration::from_secs(delay));
            assert_eq!(decision.parked, parked);
        }
    }
}

struct SlowInspectionBackend {
    inner: InMemoryHostedBackend,
    delay: Duration,
    completed_at: Arc<std::sync::OnceLock<i64>>,
}

#[async_trait::async_trait]
impl HostedBackend for SlowInspectionBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        if matches!(&request, RequestFrame::RuntimeStatus(_)) && self.completed_at.get().is_none() {
            tokio::time::sleep(self.delay).await;
            self.completed_at
                .set(mongodb::bson::DateTime::now().timestamp_millis())
                .unwrap();
            return Err(AdapterError::Unavailable(
                "fixture runtime inspection delayed".into(),
            ));
        }
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

async fn make_retry_due(fixture: &ScopedDeleteFixture, agent: &Agent, lease: &ActiveOpLease) {
    // Move only the fixture's retry clock and incumbent expiry after checking the actual due time.
    let now = layer2_core::now_rfc3339();
    let changed = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                "work_ready_at": &agent.work.ready_at,
            },
            doc! {"$set": {
                "op_lease.lease_until_ms": 1_i64,
                "work_ready_at": &now,
                "record.work.ready_at": &now,
            }},
        )
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn takeover_preserves_attempts_and_refuses_the_expired_holder() {
    for (op, effect, terminal) in [
        (
            MajorOpKind::StopAgent,
            ReceiverEffect::Stop,
            AgentStatus::Stopped,
        ),
        (
            MajorOpKind::DeleteAgent,
            ReceiverEffect::Purge,
            AgentStatus::Deleted,
        ),
    ] {
        let (fixture, receiver) = scoped_receiver().await;
        let (admitted, mut lease) = prepare_control(&fixture, "scoped-control-retry", op).await;
        let candidate = fixture.candidate(&admitted.id).await;
        let calls_before = receiver.mutations().len();
        let mut expected_history = fixture
            .harness
            .store
            .agent_log_prefix(&admitted.id, admitted.conversation.last_seq)
            .await
            .unwrap();
        assert_eq!(
            expected_history.last().unwrap().seq,
            admitted.conversation.last_seq
        );
        let mut previous = admitted.clone();
        for (attempt, delay) in [(1, 30), (2, 60)] {
            receiver.refuse(
                effect,
                AdapterError::RuntimeLedgerHold("fixture control held".into()),
            );
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
            let current = fixture.harness.stored(&admitted.id).await;
            let current_lease = fixture.lease(&admitted.id).await;
            assert_eq!(current.status, admitted.status);
            assert_eq!(current.work.attempts, attempt);
            assert_eq!(
                layer2_core::seconds_from_rfc3339(&current.work.ready_at).unwrap()
                    - layer2_core::seconds_from_rfc3339(&current.updated_at).unwrap(),
                delay,
            );
            assert_eq!(current.work.receipts, admitted.work.receipts);
            let prior_tail = expected_history.last().unwrap();
            let prior_seq = prior_tail.seq;
            let prior_digest =
                MongoSandboxStore::agent_control_retry_tail_digest(prior_tail).unwrap();
            if attempt == 1 {
                expected_history.push(AgentLogEntry {
                    agent_id: admitted.id.clone(),
                    seq: prior_seq + 1,
                    appended_at: current.updated_at.clone(),
                    kind: AgentLogKind::ControlOperationFailed {
                        op_kind: op,
                        op_id: lease.op_id.clone(),
                        originating_fence: lease.originating_fence(),
                        failure: TypedFailure {
                            class: AGENT_RUNTIME_LEDGER_HOLD.into(),
                            detail: AGENT_RUNTIME_LEDGER_HOLD_DETAIL.into(),
                        },
                    },
                });
            }
            let marker = expected_history.last().unwrap();
            let mut expected_conversation = admitted.conversation.clone();
            expected_conversation.last_seq = marker.seq;
            assert_eq!(current.conversation, expected_conversation);
            assert_eq!(
                fixture
                    .harness
                    .store
                    .agent_log_prefix(&admitted.id, marker.seq)
                    .await
                    .unwrap(),
                expected_history
            );
            let row = fixture.row(&admitted.id).await;
            let retry = row.get_document("agent_control_retry").unwrap();
            assert_eq!(retry.get_str("operation_id").unwrap(), lease.op_id);
            assert_eq!(
                retry.get_i64("originating_fence").unwrap(),
                i64::try_from(lease.originating_fence()).unwrap()
            );
            assert_eq!(
                retry.get_i64("write_fence").unwrap(),
                i64::try_from(current_lease.op_fence).unwrap()
            );
            assert_eq!(
                retry.get_str("failure_class").unwrap(),
                AGENT_RUNTIME_LEDGER_HOLD
            );
            assert_eq!(
                retry.get_i64("tail_seq").unwrap(),
                i64::try_from(prior_seq).unwrap()
            );
            assert_eq!(
                retry.get_binary_generic("tail_digest").unwrap(),
                &prior_digest.bytes
            );
            assert_eq!(
                retry.get_i64("published_tail_seq").unwrap(),
                i64::try_from(marker.seq).unwrap()
            );
            let marker_digest = MongoSandboxStore::agent_control_retry_tail_digest(marker).unwrap();
            assert_eq!(
                retry.get_binary_generic("published_tail_digest").unwrap(),
                &marker_digest.bytes
            );
            assert_eq!(current_lease.op_id, lease.op_id);
            assert_eq!(current_lease.originating_fence(), lease.originating_fence());
            assert_eq!(current_lease.deadline_at_ms, lease.deadline_at_ms);
            if attempt == 2 {
                assert!(current_lease.op_fence > lease.op_fence);
                let authority = fixture
                    .coordinator
                    .acquire_target(&AgentPlacementTarget {
                        agent_id: admitted.id.clone(),
                        sandbox_id: admitted.sandbox_id.clone(),
                    })
                    .await
                    .unwrap()
                    .unwrap();
                let result = authority
                    .run(fixture.harness.store.retry_scoped_agent_control(
                        &previous,
                        &lease,
                        None,
                        "fixture_expired_retry",
                        Duration::from_secs(30),
                    ))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(result, TransitionOutcome::StaleFence);
                assert_eq!(fixture.harness.stored(&admitted.id).await, current);
            }
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
            assert_eq!(fixture.harness.stored(&admitted.id).await, current);
            make_retry_due(&fixture, &current, &current_lease).await;
            previous = current;
            lease = current_lease;
        }

        assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
        let progressed = fixture.harness.stored(&admitted.id).await;
        assert_eq!(progressed.status, terminal);
        assert_eq!(progressed.work.attempts, 0);
        assert_eq!(
            fixture
                .harness
                .store
                .agent_log_prefix(&admitted.id, expected_history.last().unwrap().seq)
                .await
                .unwrap(),
            expected_history
        );
        let mutations = receiver.mutations();
        let requests: Vec<_> = mutations[calls_before..]
            .iter()
            .map(request_identity)
            .collect();
        assert_eq!(requests.len(), 3);
        for pair in requests.windows(2) {
            assert!(pair[1].0 > pair[0].0);
            assert_eq!((&pair[1].1, &pair[1].2), (&pair[0].1, &pair[0].2));
        }
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_retry_keeps_its_delay_after_slow_runtime_inspection() {
    for delay in [
        Duration::from_secs(2),
        ActiveOpLease::LEASE_DURATION + Duration::from_secs(1),
    ] {
        let completed_at = Arc::new(std::sync::OnceLock::new());
        let observed = completed_at.clone();
        let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(move |inner| {
            Arc::new(SlowInspectionBackend {
                inner,
                delay,
                completed_at: observed,
            })
        })))
        .await;
        let harness = &fixture.harness;
        harness.backend.record_receiver_observations();
        let (admitted, lease) =
            prepare_control(&fixture, "slow-startup-retry", MajorOpKind::StartAgent).await;
        let candidate = fixture.candidate(&admitted.id).await;
        let outcome = fixture.run(&candidate).await;
        let stored = harness.stored(&admitted.id).await;
        let retry = fixture.lease(&admitted.id).await;
        assert_eq!(stored.status, AgentStatus::Starting);
        assert_eq!(stored.work.receipts, admitted.work.receipts);
        assert_eq!(stored.work.cleanup_debt, admitted.work.cleanup_debt);
        assert_eq!(
            stored.conversation.first_message,
            admitted.conversation.first_message
        );
        assert_eq!(retry.op_id, lease.op_id);
        assert_eq!(retry.originating_fence(), lease.originating_fence());
        assert_eq!(retry.deadline_at_ms, lease.deadline_at_ms);
        assert!(harness
            .backend
            .open_agent_complete_observations()
            .is_empty());

        if delay > ActiveOpLease::LEASE_DURATION {
            assert_eq!(outcome, ScheduleOutcome::Idle);
            assert_eq!(stored.work.attempts, admitted.work.attempts);
            assert_eq!(stored.work.ready_at, admitted.work.ready_at);
            assert!(completed_at.get().is_none());
            fixture.database.drop().await.unwrap();
            continue;
        }

        assert_eq!(outcome, ScheduleOutcome::Completed);
        assert_eq!(stored.work.attempts, admitted.work.attempts + 1);
        let completed_at = *completed_at.get().unwrap();
        let ready_at = mongodb::bson::DateTime::parse_rfc3339_str(&stored.work.ready_at)
            .unwrap()
            .timestamp_millis();
        assert!(ready_at >= completed_at + 200);
        assert!(retry.lease_until_ms <= ready_at);
        make_retry_due(&fixture, &stored, &retry).await;

        assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
        let ready = harness.stored(&admitted.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.work.attempts, 0);
        assert_eq!(harness.backend.open_agent_complete_observations().len(), 1);
        fixture.database.drop().await.unwrap();
    }
}
