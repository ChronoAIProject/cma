mod rollback_fence;

use super::*;
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{
    OpenAgentCompleteRequest, OpenAgentCompleteResponse, RestartAgentRequest, RestartAgentResponse,
};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use tokio::sync::oneshot;

struct HeldRestartReply {
    observed: oneshot::Sender<RestartAgentResponse>,
    release: oneshot::Receiver<()>,
    delivered: oneshot::Sender<bool>,
}

struct ControlFixtureBackend {
    inner: InMemoryHostedBackend,
    hold: Mutex<Option<HeldRestartReply>>,
    refuse_open: bool,
}

#[async_trait::async_trait]
impl HostedBackend for ControlFixtureBackend {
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
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &RestartAgentRequest,
    ) -> layer3_adapter::Result<RestartAgentResponse> {
        let reply = self.inner.restart_agent(handle, request).await?;
        let hold = self.hold.lock().unwrap().take();
        let Some(hold) = hold else { return Ok(reply) };
        let (send, receive) = oneshot::channel();
        hold.observed.send(reply.clone()).unwrap();
        // The receiver can retain an acknowledgement after the caller times out.
        tokio::spawn(async move {
            if hold.release.await.is_ok() {
                let _ = hold.delivered.send(send.send(reply).is_ok());
            }
        });
        receive
            .await
            .map_err(|_| AdapterError::Unavailable("fixture reply abandoned".into()))
    }

    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &OpenAgentCompleteRequest,
    ) -> layer3_adapter::Result<OpenAgentCompleteResponse> {
        if self.refuse_open {
            return Err(AdapterError::Rejected("fixture refused startup".into()));
        }
        self.inner.open_agent_complete(handle, request).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

pub(super) async fn exercise_c5_restart_45s_late_open_cannot_publish() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::{agent_process_proof::RestartObservation, agent_worker::ScheduleOutcome};
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::AgentStopRequest;
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
    use layer2_core::{Authorization, Caller, Capability};

    let (observed, committed) = oneshot::channel();
    let (release, resume) = oneshot::channel();
    let (delivered, late_delivery) = oneshot::channel();
    let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(move |inner| {
        Arc::new(ControlFixtureBackend {
            inner,
            hold: Mutex::new(Some(HeldRestartReply {
                observed,
                release: resume,
                delivered,
            })),
            refuse_open: false,
        })
    })))
    .await;
    let coordinator = fixture.coordinator.clone();
    let maintenance = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            coordinator.maintain().await.unwrap();
        }
    });
    let harness = &fixture.harness;
    let agent = harness.admit("restart-timeout", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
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
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Stopped);
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let service = AgentRestartService::new(
        harness.store.clone(),
        Arc::new(RestartObservation {
            store: harness.store.clone(),
        }),
    );
    let accepted = service
        .restart(&caller, &agent.id, "restart-timeout")
        .await
        .unwrap();
    let lease = fixture.lease(&agent.id).await;
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    let accepted_ms = layer2_core::seconds_from_rfc3339(&accepted.accepted_at).unwrap() * 1_000;
    assert_eq!(
        u64::try_from(lease.deadline_at_ms).unwrap(),
        accepted_ms + 45_000
    );
    let first = fixture.run(&candidate);
    tokio::pin!(first);
    let reply = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            reply = committed => reply.unwrap(),
            outcome = &mut first => panic!("Restart finished before the receiver opened the slot: {outcome:?}"),
        }
    }).await.unwrap();
    assert_eq!(reply.authority_fence, lease.op_fence);
    let pending = fixture.lease(&agent.id).await;
    assert_eq!(pending.op_id, lease.op_id);
    assert_eq!(pending.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(pending.phase, OpExecPhase::Executing);
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Restarting
    );
    tokio::time::timeout(Duration::from_secs(12), first)
        .await
        .expect("the attempt must release its expired worker lease");
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let remaining = u64::try_from(lease.deadline_at_ms.saturating_sub(now_ms)).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(remaining)).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let rollback_lease = fixture.lease(&agent.id).await;
    assert_eq!(rollback_lease.phase, OpExecPhase::FencingRollback);
    let rolling_back = harness.stored(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    let row = fixture.row(&agent.id).await;
    let finality = row.get_document("agent_restart_rollback_finality").unwrap();
    let reservation = finality.get_document("reservation").unwrap();
    assert!(
        reservation.get_i64("authority_fence").unwrap()
            > i64::try_from(reply.authority_fence).unwrap()
    );
    rollback_fence::assert_settled_fence(&fixture.database, &rolling_back, &rollback_lease, &row)
        .await;
    assert!(!row.contains_key("agent_restart_open_qualification"));
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());
    release.send(()).unwrap();
    assert!(!tokio::time::timeout(Duration::from_secs(5), late_delivery)
        .await
        .unwrap()
        .unwrap());
    assert_eq!(harness.stored(&agent.id).await, stopped);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    rollback_fence::assert_subsequent_restart(
        &fixture,
        &service,
        &caller,
        &stopped,
        &rollback_lease,
    )
    .await;
    maintenance.abort();
    fixture.database.drop().await.unwrap();
}

async fn refused_open_fixture() -> super::cleanup_scheduling_tests::ScopedDeleteFixture {
    super::cleanup_scheduling_tests::ScopedDeleteFixture::with_runtime(Some(Box::new(|inner| {
        Arc::new(ControlFixtureBackend {
            inner,
            hold: Mutex::new(None),
            refuse_open: true,
        })
    })))
    .await
}

pub(super) async fn exercise_terminal_runtime_rejection_fails_agent_and_worktree_atomically() {
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = refused_open_fixture().await;
    let harness = &fixture.harness;
    let agent = harness.admit("rejected", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let failed = harness.stored(&agent.id).await;
    let worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert!(failed.work.is_settled());
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("startup_failure_receipt"));
    assert_eq!(
        failed
            .failure
            .as_ref()
            .map(|failure| failure.class.as_str()),
        Some("agent_startup_refused")
    );
    let logs = harness.store.agent_log(&agent.id, 0, 20).await.unwrap();
    assert!(matches!(
        logs.last().map(|entry| &entry.kind),
        Some(AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        })
    ));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_retains_resources_then_delete_removes_them_in_runtime_order() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("cleanup", Vec::new()).await;
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = Harness::target(&ready);
    let slot = AgentSlot::new(agent.id.as_str());
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = (harness.workspace.name.clone(), worktree.name);
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(harness.registry.resolve(&target).is_none());
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(snapshot.homes.contains_key(&slot));
    assert!(snapshot.worktrees.contains_key(&checkout));
    let stop = fixture.lease(&agent.id).await;
    let acknowledgement = harness
        .store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(acknowledgement.stop.operation_id, stop.op_id);
    assert_eq!(
        Some(&acknowledgement.conversation_id),
        ready.conversation.conversation_id.as_ref()
    );

    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.work.is_settled());
    let delete = fixture.lease(&agent.id).await;
    assert!(delete.op_fence > stop.op_fence);
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(!snapshot.homes.contains_key(&slot));
    assert!(!snapshot.worktrees.contains_key(&checkout));
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    let stopped_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
        .unwrap();
    let deleted_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Deleted))
        .unwrap();
    assert!(stopped_index < deleted_index);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_deletion_after_rejected_creation_compensates_durable_intent() {
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = refused_open_fixture().await;
    let harness = &fixture.harness;
    let agent = harness.admit("failed-cleanup", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let failed = harness.stored(&agent.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    let before = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(before.agents.is_empty() && before.worktrees.is_empty() && before.homes.is_empty());
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&failed),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();

    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.work.cleanup_debt.is_empty());
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("agent_delete_finality"));
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_stop_and_delete_before_startup_skip_every_runtime_agent_resource() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("early-stop", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    let before = harness.backend.snapshot(&harness.runtime).await.unwrap();
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(stopped.conversation.conversation_id.is_none());
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Deleted);
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("agent_delete_finality"));
    assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    fixture.database.drop().await.unwrap();
}
