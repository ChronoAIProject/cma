//! Cleanup publication aborts preserve the claimed operation and its retry identity.
use super::cleanup_scheduling_tests::{admit_delete, ScopedDeleteFixture};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::store::AgentStopRequest;
use layer3_adapter::hosted::{HostedBackend, HostedMutation, HostedMutationReceipt};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{PurgeAgentSlotRequest, PurgeAgentSlotResponse};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use mongodb::{bson::doc, options::ClientOptions, Client};

mod retirement;

async fn claimed_cleanup() -> (Harness, Agent, SystemTime) {
    let h = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut original = h.admit("retained-cleanup-conflict", Vec::new()).await;
    let revision = original.revision;
    let now = SystemTime::now();
    let stamp = rfc3339_at(now);
    original
        .transition(
            AgentStatus::Stopped,
            stamp.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    original.request_delete(stamp.clone()).unwrap();
    let mut worktree = h
        .store
        .get_worktree(&original.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let tree_revision = worktree.revision;
    worktree.transition(WorktreeStatus::Failed).unwrap();
    h.store
        .save_worktree(tree_revision, worktree)
        .await
        .unwrap();
    // Seed a retained Delete at its original work step so the retry and
    // revision rules can be tested independently of remote dispatch.
    original.revision = revision + 1;
    h.store
        .save_agent(revision, original.clone())
        .await
        .unwrap();
    let now = SystemTime::now().max(ledger_hold_tests::due(&original));
    let claimed = h
        .store
        .claim_agent_work(
            &original.id,
            "agent-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    (h, claimed, now)
}

#[tokio::test]
async fn cleanup_conflict_keeps_concurrent_metadata_and_retries_original_step() {
    let (h, claimed, now) = claimed_cleanup().await;
    let mut updated = claimed.clone();
    updated.title = Some("Owner title during cleanup".into());
    updated.revision += 1;
    h.store
        .save_agent(claimed.revision, updated.clone())
        .await
        .unwrap();
    h.worker
        .finish_cleanup_attempt(
            &claimed,
            Err(layer2_core::sandbox::store::SandboxStoreError::Conflict),
            now,
        )
        .await
        .unwrap();
    let retry = h.stored(&claimed.id).await;
    ledger_hold_tests::preserved(&updated, &retry);
    assert_eq!(retry.title, updated.title);
    assert_eq!(retry.work.attempts, 1);
    assert!(ledger_hold_tests::due(&retry) < now + Duration::from_secs(5));
    let next = SystemTime::now().max(ledger_hold_tests::due(&retry));
    let successor = h
        .store
        .claim_agent_work(
            &claimed.id,
            "agent-worker",
            rfc3339_at(next),
            rfc3339_at(next + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.work.step, claimed.work.step);
    assert!(successor.work.lease.unwrap().fence > claimed.work.lease.unwrap().fence);
    assert_eq!(successor.title, updated.title);
}

#[tokio::test]
async fn cleanup_unknown_commits_and_replaced_or_expired_claims_are_untouched() {
    use layer2_core::sandbox::store::SandboxStoreError;
    for replace in [false, true] {
        let (h, claimed, now) = claimed_cleanup().await;
        for result in [
            Ok(()),
            Err(SandboxStoreError::Unavailable("unknown commit".into())),
            Err(SandboxStoreError::AgentLogCapacityExceeded),
        ] {
            assert_eq!(
                h.worker
                    .finish_cleanup_attempt(&claimed, result.clone(), now)
                    .await,
                result
            );
            assert_eq!(h.stored(&claimed.id).await, claimed);
        }
        let later = now + Duration::from_secs(31);
        let expected = if replace {
            h.store
                .claim_agent_work(
                    &claimed.id,
                    "replacement",
                    rfc3339_at(later),
                    rfc3339_at(later + Duration::from_secs(30)),
                )
                .await
                .unwrap()
                .unwrap()
        } else {
            claimed.clone()
        };
        assert_eq!(
            h.worker
                .finish_cleanup_attempt(&claimed, Err(SandboxStoreError::Conflict), later)
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(h.stored(&claimed.id).await, expected);
    }
}

#[tokio::test]
async fn cleanup_claim_refresh_accepts_only_display_and_log_metadata() {
    use super::super::agent_worker::same_cleanup_claim;
    let (_h, claimed, now) = claimed_cleanup().await;
    let mut metadata = claimed.clone();
    metadata.revision += 1;
    metadata.conversation.last_seq += 1;
    metadata.title = Some("Renamed".into());
    metadata.updated_at = rfc3339_at(now + Duration::from_secs(1));
    assert!(same_cleanup_claim(&claimed, &metadata, "agent-worker", now));
    for changed in [
        "fence", "holder", "step", "runtime", "stop", "profile", "parent", "input", "attempts",
    ] {
        let mut candidate = metadata.clone();
        match changed {
            "fence" => candidate.work.lease.as_mut().unwrap().fence += 1,
            "holder" => candidate.work.lease.as_mut().unwrap().holder = "replacement".into(),
            "step" => candidate.work.step = AgentWorkStep::PublishDeleted,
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
        assert!(
            !same_cleanup_claim(&claimed, &candidate, "agent-worker", now),
            "{changed}"
        );
    }
    let mut startup = claimed.clone();
    startup.work.step = AgentWorkStep::AddWorktree;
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
    assert_eq!(terminal.work.step, AgentWorkStep::None);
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
