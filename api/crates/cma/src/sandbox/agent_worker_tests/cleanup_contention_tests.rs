//! Cleanup publication aborts preserve the claimed operation and its retry identity.
use super::cleanup_scheduling_tests::{admit_delete, ScopedDeleteFixture};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentWorkMutation, SandboxStoreError};
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{PurgeAgentSlotRequest, PurgeAgentSlotResponse};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use mongodb::{bson::doc, options::ClientOptions, Client};

mod retirement;

async fn claimed_cleanup() -> (Harness, Agent, SystemTime) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut claimed = harness.admit("retained-cleanup-conflict", Vec::new()).await;
    let original_revision = claimed.revision;
    let now = SystemTime::now();
    let stamp = rfc3339_at(now);
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    claimed.status = AgentStatus::Deleting;
    claimed.revision = original_revision + 1;
    claimed.updated_at.clone_from(&stamp);
    claimed.work.settle(stamp);
    claimed.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "fixture-delete".into(),
        MajorOpKind::DeleteAgent,
        "agent-worker".into(),
        now_ms,
    ));
    harness
        .store
        .save_agent(original_revision, claimed.clone())
        .await
        .unwrap();
    (harness, claimed, now)
}

#[tokio::test]
async fn cleanup_conflict_keeps_concurrent_metadata_and_retries_original_operation() {
    use super::super::agent_worker::same_cleanup_claim;

    let (harness, claimed, now) = claimed_cleanup().await;
    let lease = claimed.operation_lease().unwrap();
    let mut updated = claimed.clone();
    updated.title = Some("Owner title during cleanup".into());
    updated.revision += 1;
    harness
        .store
        .save_agent(claimed.revision, updated.clone())
        .await
        .unwrap();
    assert!(same_cleanup_claim(
        &claimed,
        &updated,
        &lease.owner_member,
        now
    ));
    let tail = harness
        .store
        .agent_log_entry(&updated.id, updated.conversation.last_seq)
        .await
        .unwrap();
    let due = now + Duration::from_secs(1);
    let retry = AgentWorkMutation::plan_scoped_retry(
        &updated,
        lease,
        tail.as_ref(),
        tail.as_ref(),
        &rfc3339_at(now),
        &rfc3339_at(due),
    )
    .unwrap();
    assert_eq!(retry.expected_agent_revision, updated.revision);
    assert_eq!(retry.agent.title, updated.title);
    assert_eq!(retry.agent.work.attempts, updated.work.attempts + 1);
    assert_eq!(retry.agent.work.ready_at, rfc3339_at(due));
    assert!(retry.agent_logs.is_empty());
    let retained = retry.agent.operation_lease().unwrap();
    assert_eq!(retained, lease);
    let next = retained.reacquire_expired(retained.lease_until_ms).unwrap();
    assert!(next.op_fence > lease.op_fence);
    assert_eq!(next.op_id, lease.op_id);
    assert_eq!(next.originating_fence(), lease.originating_fence());
    assert_eq!(
        next.effect_keys(claimed.id.as_str())
            .supervisor_operation_key("purge_agent_slot"),
        lease
            .effect_keys(claimed.id.as_str())
            .supervisor_operation_key("purge_agent_slot"),
    );
}

#[tokio::test]
async fn cleanup_retry_refuses_replaced_or_expired_custody_and_mismatched_history() {
    let (harness, claimed, now) = claimed_cleanup().await;
    let lease = claimed.operation_lease().unwrap();
    let tail = harness
        .store
        .agent_log_entry(&claimed.id, claimed.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let due = rfc3339_at(now + Duration::from_secs(1));
    assert!(matches!(
        AgentWorkMutation::plan_scoped_retry(
            &claimed,
            lease,
            Some(&tail),
            None,
            &rfc3339_at(now),
            &due,
        ),
        Err(SandboxStoreError::SequenceConflict)
    ));
    let later = now + ActiveOpLease::LEASE_DURATION + Duration::from_secs(1);
    let next_at = rfc3339_at(later + Duration::from_secs(1));
    for replace in [false, true] {
        let mut current = claimed.clone();
        if replace {
            current.hydrate_operation_lease(
                lease.take_over("replacement".into(), lease.lease_until_ms),
            );
        }
        assert!(matches!(
            AgentWorkMutation::plan_scoped_retry(
                &current,
                lease,
                Some(&tail),
                Some(&tail),
                &rfc3339_at(later),
                &next_at,
            ),
            Err(SandboxStoreError::Conflict)
        ));
    }
    assert_eq!(harness.stored(&claimed.id).await, claimed);
}

#[tokio::test]
async fn cleanup_claim_refresh_accepts_metadata_and_forward_renewal_only() {
    use super::super::agent_worker::same_cleanup_claim;
    let (_h, claimed, now) = claimed_cleanup().await;
    let mut metadata = claimed.clone();
    metadata.revision += 1;
    metadata.conversation.last_seq += 1;
    metadata.title = Some("Renamed".into());
    metadata.updated_at = rfc3339_at(now + Duration::from_secs(1));
    assert!(same_cleanup_claim(&claimed, &metadata, "agent-worker", now));
    let mut renewed = metadata.operation_lease().unwrap().clone();
    renewed.lease_until_ms += 1000;
    metadata.hydrate_operation_lease(Some(renewed));
    assert!(same_cleanup_claim(&claimed, &metadata, "agent-worker", now));
    for changed in [
        "deadline",
        "expiry",
        "operation",
        "fence",
        "holder",
        "kind",
        "phase",
        "status",
        "runtime",
        "stop",
        "profile",
        "parent",
        "input",
        "attempts",
    ] {
        let mut candidate = metadata.clone();
        let mut lease = candidate.operation_lease().unwrap().clone();
        match changed {
            "deadline" => lease.deadline_at_ms += 1,
            "expiry" => lease.lease_until_ms -= 1001,
            "operation" => lease.op_id.push('x'),
            "fence" => lease.op_fence += 1,
            "holder" => lease.owner_member = "replacement".into(),
            "kind" => lease.op_kind = MajorOpKind::StopAgent,
            "phase" => lease.phase = OpExecPhase::FencingRollback,
            "status" => candidate.status = AgentStatus::Stopped,
            "runtime" => candidate.conversation.runtime_generation = Some(99),
            "stop" => {
                candidate.requested_stop_reason = if candidate.requested_stop_reason.is_some() {
                    None
                } else {
                    Some(AgentStopReason::Owner)
                }
            }
            "profile" => candidate.profile.content.system_prompt = "changed".into(),
            "parent" => candidate.sandbox_id = SandboxId::generate(),
            "input" => {
                candidate.conversation.first_message =
                    Some(FirstMessageRecord::new("late", "new input", rfc3339_at(now)).unwrap())
            }
            "attempts" => candidate.work.attempts += 1,
            _ => unreachable!(),
        }
        candidate.hydrate_operation_lease(Some(lease));
        assert!(
            !same_cleanup_claim(&claimed, &candidate, "agent-worker", now),
            "{changed}"
        );
    }
    let mut startup = claimed.clone();
    startup.status = AgentStatus::Starting;
    let mut lease = startup.operation_lease().unwrap().clone();
    lease.op_kind = MajorOpKind::StartAgent;
    startup.hydrate_operation_lease(Some(lease));
    assert!(!same_cleanup_claim(&startup, &startup, "agent-worker", now));
}

struct PurgePublicationFault {
    inner: InMemoryHostedBackend,
    admin: Client,
    app: String,
    requests: Arc<Mutex<Vec<PurgeAgentSlotRequest>>>,
}

#[async_trait::async_trait]
impl HostedBackend for PurgePublicationFault {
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

    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &PurgeAgentSlotRequest,
    ) -> layer3_adapter::Result<PurgeAgentSlotResponse> {
        let response = self.inner.purge_agent_slot(handle, request).await?;
        let first = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(request.clone());
            requests.len() == 1
        };
        if first {
            // The receiver has already completed the purge. Abort the
            // publication transaction, without disrupting the preceding claim.
            self.admin
                .database("admin")
                .run_command(doc! {
                    "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
                    "data": {"failCommands": ["update"], "appName": &self.app,
                        "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"]},
                })
                .await
                .unwrap();
        }
        Ok(response)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn cleanup_publication_conflicts_release_only_the_original_claim_and_finish_same_child() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let app = format!("cma-cleanup-conflict-{}", uuid::Uuid::new_v4().simple());
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = requests.clone();
    let fault_admin = admin.clone();
    let fixture = ScopedDeleteFixture::with_client(
        client,
        Some(Box::new(move |inner| {
            Arc::new(PurgePublicationFault {
                inner,
                admin: fault_admin,
                app,
                requests: observed,
            })
        })),
    )
    .await;
    let original = admit_delete(&fixture, "publication-conflict").await;
    let candidate = fixture.candidate(&original.id).await;
    let lease = fixture.lease(&original.id).await;
    let result = fixture.try_run(&candidate).await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .expect("disable the app-scoped failpoint before assertions");
    assert!(
        result.is_err(),
        "the injected publication abort was not observed"
    );
    assert_eq!(fixture.harness.stored(&original.id).await, original);
    let row = fixture.row(&original.id).await;
    assert!(!row.contains_key("agent_delete_finality"));
    let runtime = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    let slot = AgentSlot::new(original.id.as_str());
    assert!(!runtime.agents.contains_key(&slot));
    assert!(!runtime.homes.contains_key(&slot));
    assert!(runtime.worktrees.is_empty());

    let updated = fixture
        .database
        .collection::<mongodb::bson::Document>("agents")
        .update_one(
            doc! {"_id": original.id.as_str(), "op_lease.op_id": &lease.op_id},
            doc! {"$set": {"op_lease.lease_until_ms": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let terminal = fixture.harness.stored(&original.id).await;
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert!(terminal.work.is_settled());
    assert_eq!(terminal.id, original.id);
    assert_eq!(terminal.worktree_id, original.worktree_id);
    assert_eq!(terminal.workspace_id, original.workspace_id);
    assert_eq!(terminal.sandbox_id, original.sandbox_id);
    assert!(fixture
        .row(&original.id)
        .await
        .contains_key("agent_delete_finality"));
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    let sent = requests.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].request, sent[1].request);
    assert_eq!(sent[0].provenance, sent[1].provenance);
    assert!(sent[0].authority_fence < sent[1].authority_fence);
    fixture.database.drop().await.unwrap();
}
