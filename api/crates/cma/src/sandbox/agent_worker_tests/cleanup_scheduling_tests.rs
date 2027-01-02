use super::*;
use layer2_core::sandbox::store::AgentStopRequest;

use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::AgentStartupWrites;
use crate::sandbox::agent_worker::{ConnectionSweep, ScheduleOutcome};
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
use crate::store::agent_log_segments::startup_failure::{
    tests::configure_funding, MongoAgentStartupCustody,
};
use crate::store::{agent_ownership::MongoAgentOwnership, MongoSandboxStore};
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer3_adapter::hosted::HostedBackend;
use mongodb::{
    bson::{doc, Document},
    Client,
};

mod member_fence_contention;
mod scoped_fixture;
mod startup_member_permit;

pub(super) struct ScopedDeleteFixture {
    pub(super) database: mongodb::Database,
    pub(super) harness: Harness<MongoSandboxStore>,
    worker: Arc<AgentWorker>,
    routing: DispatchRouting,
    pub(super) coordinator: Arc<OwnershipCoordinator>,
    pub(super) attachments: Arc<ObservedAttachments>,
}

#[derive(Default)]
pub(super) struct ObservedAttachments(pub(super) AtomicUsize);

#[async_trait::async_trait]
impl ScopedAgentConnections for ObservedAttachments {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        Ok(0)
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }

    async fn attach_ready(
        &self,
        _: &AgentOperationClaim,
        _: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

impl ScopedDeleteFixture {
    pub(super) fn startup_output_stream(attachment: &Document, id: &AgentId) -> uuid::Uuid {
        // The in-memory runtime allocates its output stream from the process identity.
        let name = format!(
            "{}\0{}\0{}",
            attachment.get_str("boot_id").unwrap(),
            attachment.get_str("rt_op_id").unwrap(),
            id.as_str(),
        );
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes())
    }

    pub(super) async fn row(&self, id: &AgentId) -> Document {
        self.database
            .collection("agents")
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn admit_with_funded_prompt(&self, key: &str) -> Agent {
        configure_funding(&self.database, &self.harness.workspace.owner).await;
        self.harness
            .admit_with_first_message(key, Vec::new(), Some("first prompt"))
            .await
    }

    pub(super) async fn lease(&self, id: &AgentId) -> ActiveOpLease {
        let row = self.row(id).await;
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap()
    }

    pub(super) async fn assert_deleted_replay_and_history(
        &self,
        request: AgentDeleteRequest,
        current: &Agent,
        deleted: &Agent,
    ) {
        assert_eq!(
            self.harness
                .store
                .schedule_agent_delete(request)
                .await
                .unwrap()
                .agent(),
            deleted
        );
        let history = self
            .harness
            .store
            .agent_log(&current.id, current.conversation.last_seq, 10)
            .await
            .unwrap();
        assert_eq!(
            history
                .iter()
                .filter(|entry| entry.kind == AgentLogKind::Deleted)
                .count(),
            1
        );
        let terminal = history.last().unwrap();
        assert_eq!(terminal.kind, AgentLogKind::Deleted);
        assert_eq!(terminal.seq, deleted.conversation.last_seq);
        assert_eq!(
            Some(terminal.appended_at.as_str()),
            deleted.deleted_at.as_deref()
        );
    }

    pub(super) async fn candidate(&self, id: &AgentId) -> ScopedCandidate<AgentId> {
        let placement = self.routing.snapshot(tokio::time::Instant::now()).unwrap();
        self.worker
            .due_work_in(SystemTime::now(), 8, &placement.work_scope().unwrap())
            .await
            .unwrap()
            .into_iter()
            .find(|candidate| &candidate.id == id)
            .expect("the admitted operation must be discoverable")
    }

    pub(super) async fn run(&self, candidate: &ScopedCandidate<AgentId>) -> ScheduleOutcome {
        self.try_run(candidate).await.unwrap()
    }

    pub(super) async fn try_run(
        &self,
        candidate: &ScopedCandidate<AgentId>,
    ) -> Result<ScheduleOutcome, crate::sandbox::lifecycle_failure::LifecycleTaskFailure> {
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&candidate.id));
        self.try_run_attempt(candidate, &attempt).await
    }

    pub(super) async fn try_run_attempt(
        &self,
        candidate: &ScopedCandidate<AgentId>,
        attempt: &LifecycleAttempt,
    ) -> Result<ScheduleOutcome, crate::sandbox::lifecycle_failure::LifecycleTaskFailure> {
        self.worker
            .run_scheduled_outcome_in(candidate, SystemTime::now(), attempt, &self.routing)
            .await
    }
}

pub(super) async fn admit_stopped(fixture: &ScopedDeleteFixture, key: &str) -> Agent {
    let harness = &fixture.harness;
    let admitted = harness.admit(key, Vec::new()).await;
    let candidate = fixture.candidate(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stop = fixture.lease(&admitted.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&admitted.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(fixture.lease(&admitted.id).await.op_fence, stop.op_fence);
    let slot = AgentSlot::new(admitted.id.as_str());
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!runtime.agents.contains_key(&slot));
    assert!(runtime.homes.contains_key(&slot));
    assert_eq!(runtime.worktrees.len(), 1);
    stopped
}

pub(super) async fn admit_delete(fixture: &ScopedDeleteFixture, key: &str) -> Agent {
    let stopped = admit_stopped(fixture, key).await;
    let stop = fixture.lease(&stopped.id).await;
    let result = fixture
        .harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(result.id, stopped.id);
    let lease = fixture.lease(&result.id).await;
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(lease.op_fence > stop.op_fence);
    assert_eq!(result.status, AgentStatus::Deleting);
    result
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_preserves_fresh_claims_and_exact_effect_order() {
    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "scheduled-cleanup").await;
    let admitted = fixture.lease(&deleting.id).await;
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let terminal = fixture.harness.stored(&deleting.id).await;
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert!(terminal.work.is_settled());
    assert_eq!(
        fixture.lease(&deleting.id).await.op_fence,
        admitted.op_fence
    );
    let tree = fixture
        .harness
        .store
        .get_worktree(&deleting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Removed);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let runtime = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert!(runtime.homes.is_empty());
    assert!(runtime.worktrees.is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_purges_after_numbered_deadline_under_live_custody() {
    use layer3_adapter::wire::v4::PurgeAgentSlotResponse;

    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "delete-past-numbered-deadline").await;
    let admitted = fixture.lease(&deleting.id).await;
    let key = admitted
        .effect_keys(deleting.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    let deadline = mongodb::bson::DateTime::now().timestamp_millis() - 1_000;
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": deleting.id.as_str(), "op_lease.op_id": &admitted.op_id},
            doc! {"$set": {"op_lease.deadline_at_ms": deadline}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);

    let lease = fixture.lease(&deleting.id).await;
    assert_eq!(lease.deadline_at_ms, deadline);
    assert!(lease.lease_until_ms > deadline);
    assert_eq!(lease.op_id, admitted.op_id);
    assert_eq!(lease.originating_fence(), admitted.originating_fence());
    let row = fixture.row(&deleting.id).await;
    let receipt: PurgeAgentSlotResponse = mongodb::bson::deserialize_from_document(
        row.get_document("agent_delete_finality").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(receipt.authority_fence, lease.op_fence);
    assert_eq!(receipt.receipt.rt_op_id, key.as_str());
    assert_eq!(receipt.receipt.slot.as_str(), deleting.id.as_str());
    let deleted = fixture.harness.stored(&deleting.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(
        fixture
            .harness
            .store
            .agent_log_entry(&deleted.id, deleted.conversation.last_seq)
            .await
            .unwrap()
            .unwrap()
            .kind,
        AgentLogKind::Deleted,
    );
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_recovers_lost_purge_reply_with_the_same_key() {
    use layer3_adapter::wire::v4::PurgeAgentSlotResponse;

    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "lost-purge-reply").await;
    let lease = fixture.lease(&deleting.id).await;
    let key = lease
        .effect_keys(deleting.id.as_str())
        .supervisor_operation_key("purge_agent_slot");
    let harness = &fixture.harness;
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let pending = harness.stored(&deleting.id).await;
    let claimed = fixture.lease(&deleting.id).await;
    let mut expected_lease = lease.clone();
    expected_lease.owner_member = "fixture-member".into();
    expected_lease.lease_until_ms = claimed.lease_until_ms;
    assert!(claimed.lease_until_ms > 0);
    assert_eq!(claimed, expected_lease);
    let mut expected = deleting.clone();
    expected.hydrate_operation_lease(Some(expected_lease));
    expected.revision += 1;
    expected.work.attempts += 1;
    expected.conversation.last_seq += 1;
    assert!(pending.updated_at >= deleting.updated_at);
    assert!(pending.work.ready_at > pending.updated_at);
    expected.updated_at.clone_from(&pending.updated_at);
    expected.work.ready_at.clone_from(&pending.work.ready_at);
    assert_eq!(pending, expected);
    let row = fixture.row(&deleting.id).await;
    assert!(!row.contains_key("agent_delete_finality"));
    let retry = row.get_document("agent_control_retry").unwrap();
    let marker = harness
        .store
        .agent_log_entry(&deleting.id, pending.conversation.last_seq)
        .await
        .unwrap()
        .expect("the retry must publish a durable failure marker");
    assert!(
        matches!(&marker.kind, AgentLogKind::ControlOperationFailed {
        op_kind, op_id, originating_fence, failure,
    } if *op_kind == MajorOpKind::DeleteAgent && op_id == &lease.op_id
        && *originating_fence == lease.originating_fence()
        && failure.class == "agent_cleanup_unavailable")
    );
    assert_eq!(
        retry.get_i64("published_tail_seq").unwrap(),
        i64::try_from(marker.seq).unwrap()
    );
    assert_eq!(retry.get_str("operation_id").unwrap(), lease.op_id);
    assert_eq!(
        retry.get_i64("write_fence").unwrap(),
        i64::try_from(lease.op_fence).unwrap()
    );
    assert_eq!(
        retry.get_i64("originating_fence").unwrap(),
        i64::try_from(lease.originating_fence()).unwrap()
    );
    assert_eq!(
        retry.get_i64("revision").unwrap(),
        i64::try_from(pending.revision).unwrap()
    );
    assert_eq!(
        retry.get_str("failure_class").unwrap(),
        "agent_cleanup_unavailable"
    );
    assert_eq!(retry.get_str("ready_at").unwrap(), pending.work.ready_at);
    assert_eq!(row.get_str("work_ready_at").unwrap(), pending.work.ready_at);
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(runtime.homes.is_empty());
    assert!(runtime.worktrees.is_empty());
    // Simulate lease expiry after the receiver performed the uncertain effect.
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": deleting.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {"op_lease.lease_until_ms": 1i64}},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    // Lease expiry alone cannot bypass the persisted retry schedule. Advance
    // the scheduler clock to the exact due time, keeping the witness intact.
    let due = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&pending.work.ready_at).unwrap());
    let early = LifecycleAttempt::new(Phase::Execution, Some(&candidate.id));
    assert_eq!(
        fixture
            .worker
            .run_scheduled_outcome_in(
                &candidate,
                due - Duration::from_secs(1),
                &early,
                &fixture.routing
            )
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&candidate.id));
    assert_eq!(
        fixture
            .worker
            .run_scheduled_outcome_in(&candidate, due, &attempt, &fixture.routing)
            .await
            .unwrap(),
        ScheduleOutcome::Completed
    );
    assert_eq!(
        harness.stored(&deleting.id).await.status,
        AgentStatus::Deleted
    );
    let settled = fixture.lease(&deleting.id).await;
    assert!(settled.op_fence > lease.op_fence);
    assert_eq!(settled.op_id, lease.op_id);
    assert_eq!(settled.originating_fence(), lease.originating_fence());
    let row = fixture.row(&deleting.id).await;
    let reply: PurgeAgentSlotResponse = mongodb::bson::deserialize_from_document(
        row.get_document("agent_delete_finality").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(reply.receipt.rt_op_id, key.as_str());
    assert_eq!(reply.authority_fence, settled.op_fence);
    let terminal = harness.stored(&deleting.id).await;
    assert!(crate::store::claimed_delete_receipt_for_test(&row, &terminal));
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cleanup_continuation_cannot_take_another_live_claim() {
    let fixture = ScopedDeleteFixture::new().await;
    let deleting = admit_delete(&fixture, "other-live-claim").await;
    let lease = fixture.lease(&deleting.id).await;
    let other_lease_until = mongodb::bson::DateTime::now().timestamp_millis() + 60_000;
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": deleting.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {
                "op_lease.owner_member": "other-fixture-member",
                "op_lease.lease_until_ms": other_lease_until,
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let incumbent = fixture.lease(&deleting.id).await;
    let mut expected = deleting.clone();
    expected.hydrate_operation_lease(Some(incumbent.clone()));
    assert_eq!(fixture.harness.stored(&deleting.id).await, expected);
    let candidate = fixture.candidate(&deleting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    assert_eq!(fixture.harness.stored(&deleting.id).await, expected);
    assert_eq!(fixture.lease(&deleting.id).await, incumbent);
    let harness = &fixture.harness;
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(runtime
        .homes
        .contains_key(&AgentSlot::new(deleting.id.as_str())));
    assert_eq!(runtime.worktrees.len(), 1);
    fixture.database.drop().await.unwrap();
}

mod durable_control_tests;
