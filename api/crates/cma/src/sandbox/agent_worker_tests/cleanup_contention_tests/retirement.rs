use super::*;
use crate::sandbox::agent_worker_tests::cleanup_scheduling_tests::admit_stopped;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
use crate::store::{MongoOperationStore, MongoSandboxStore};
use axum::{body::Body, http::Request, http::StatusCode, Router};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::{Authority, ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::SandboxEventKind;
use layer2_core::{sandbox_shard_id, Authorization, Capability, OutboxStatus};
use mongodb::{
    bson::{DateTime, Document},
    event::{command::CommandEvent, EventHandler},
    Database,
};
use tower::ServiceExt;

mod outcomes;
mod retry_guards;

const RETIRE_ID: &str = "fixture-retirement";
const MEMBER: &str = "fixture-member";
const RETENTION: Duration = Duration::from_secs(60);

type PublicationBarrier = (
    tokio::sync::oneshot::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);

struct Fixture {
    scoped: ScopedDeleteFixture,
    admin: Database,
    app_name: String,
    routes: Router,
    agent: Agent,
    commit_session: Arc<Mutex<Option<Document>>>,
    publication_barrier: Arc<Mutex<Option<PublicationBarrier>>>,
}

impl Fixture {
    async fn new(segmented: bool) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let app_name = format!("cleanup-retired-{}", uuid::Uuid::new_v4().simple());
        let admin_client = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        assert!(options.hosts.iter().all(|address| matches!(address,
            mongodb::options::ServerAddress::Tcp { host, .. }
                if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
        )));
        options.app_name = Some(app_name.clone());
        let commit_session = Arc::new(Mutex::new(None));
        let observed = commit_session.clone();
        let publication_barrier = Arc::new(Mutex::new(None::<PublicationBarrier>));
        let barrier = publication_barrier.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command_name == "commitTransaction" {
                *observed.lock().unwrap() =
                    Some(event.command.get_document("lsid").unwrap().clone());
            }
            if matches!(event.command.get_bool("startTransaction"), Ok(true)) {
                let pending = barrier.lock().unwrap().take();
                if let Some((entered, release)) = pending {
                    tokio::task::block_in_place(|| {
                        entered.send(()).unwrap();
                        release.recv_timeout(Duration::from_secs(15)).unwrap();
                    });
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let scoped = ScopedDeleteFixture::with_client(client, None).await;
        let admin = admin_client.database(scoped.database.name());
        let agent = admit_stopped(&scoped, "retirement-cleanup").await;
        let store = scoped.harness.store.clone();
        if segmented {
            store.install_segmented_control_fixture(&agent).await;
        }
        let operations = MongoOperationStore::open_for_test(admin.client(), admin.name())
            .await
            .unwrap();
        let routes = crate::projections::AgentProjectionServices::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            store,
            Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default()),
            scoped.harness.registry.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        )
        .router(Arc::new(operations));
        Self {
            scoped,
            admin,
            app_name,
            routes,
            agent,
            commit_session,
            publication_barrier,
        }
    }

    fn store(&self) -> &MongoSandboxStore {
        &self.scoped.harness.store
    }

    async fn delete(&self, key: &str) -> StatusCode {
        let mut request = Request::delete(format!("/api/v1/agents/{}", self.agent.id))
            .header("Idempotency-Key", key)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(
                self.agent.owner.clone(),
            ));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        self.routes.clone().oneshot(request).await.unwrap().status()
    }

    async fn owner(&self) -> Arc<Authority> {
        self.scoped
            .coordinator
            .acquire(&self.agent.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn claim(&self, store: &MongoSandboxStore, owner: &Arc<Authority>) -> Agent {
        let bucket = sandbox_shard_id(self.agent.sandbox_id.as_str());
        let scope = WorkScope {
            member_instance_id: &owner.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &[bucket],
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: self.agent.id.clone(),
            sandbox_id: self.agent.sandbox_id.clone(),
            shard_id: bucket,
            placement_revision: scope.placement_revision,
        };
        let (mut claimed, _, _, _, lease, _, _) = owner
            .run(store.claim_scoped_agent_control(&scope, &candidate, SystemTime::now()))
            .await
            .unwrap()
            .unwrap()
            .expect("due Delete");
        claimed.hydrate_operation_lease(Some(lease));
        assert_delete_custody(&claimed);
        claimed
    }

    async fn retry(
        &self,
        store: &MongoSandboxStore,
        owner: &Arc<Authority>,
        claim: &Agent,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let tail = store
            .agent_log_entry(&claim.id, claim.conversation.last_seq)
            .await?;
        owner
            .run(store.retry_scoped_agent_control(
                claim,
                claim.operation_lease().unwrap(),
                tail.as_ref(),
                "agent_cleanup_receiver_unavailable",
                Duration::from_secs(1),
            ))
            .await
            .map_err(|_| SandboxStoreError::Conflict)?
    }

    async fn seal(&self) -> Result<RetirementOutcome, SandboxStoreError> {
        self.store()
            .seal_retirement_with_wake(
                &RetireRequest {
                    sandbox_id: &self.agent.sandbox_id,
                    owner: &self.agent.owner,
                    op_id: RETIRE_ID,
                    member: MEMBER,
                    now_ms: DateTime::now().timestamp_millis(),
                },
                |_, _| {},
            )
            .await
    }

    async fn publish(&self, receipt: &RetirementReceipt) -> RetirementPublication {
        self.store()
            .publish_retirement(
                &RetireTarget {
                    sandbox_id: &receipt.sandbox_id,
                    owner: &receipt.owner,
                    op_id: &receipt.op_id,
                    write_fence: receipt.op_fence,
                },
                DateTime::now().timestamp_millis(),
                RETENTION,
            )
            .await
            .unwrap()
    }

    async fn close_debts(&self) {
        let now_ms = DateTime::now().timestamp_millis();
        let writer = self.store().outbox_debts();
        let candidates = writer
            .due_in(
                &[sandbox_shard_id(self.agent.sandbox_id.as_str())],
                now_ms,
                10,
            )
            .await
            .unwrap();
        assert!(!candidates.is_empty());
        for debt in candidates {
            let ClaimOutcome::Claimed(claim) = writer
                .claim_in(&debt, MEMBER, now_ms, now_ms + 60_000)
                .await
                .unwrap()
            else {
                panic!("expected pending retirement debt");
            };
            assert_eq!(
                writer
                    .finish_claim(
                        &claim,
                        AttemptResult::Settled {
                            evidence_id: "fixture-confirmed-effect".into(),
                        },
                        now_ms,
                    )
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Settled),
            );
        }
    }

    async fn fail(&self, times: i32, mut data: Document) {
        data.insert("appName", &self.app_name);
        self.admin
            .client()
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": times}, "data": data,
            })
            .await
            .unwrap();
    }

    async fn clear_fault(&self) {
        self.admin
            .client()
            .database("admin")
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
    }

    async fn stored(&self) -> Agent {
        self.scoped.harness.stored(&self.agent.id).await
    }

    async fn logs(&self) -> Vec<layer2_core::sandbox::AgentLogEntry> {
        self.store()
            .agent_log(&self.agent.id, 0, 100)
            .await
            .unwrap()
    }

    async fn assert_terminal(&self, original: &Agent) {
        let deleted = self.stored().await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.work.is_settled());
        assert_eq!(deleted.work.original_open, original.work.original_open);
        assert_eq!(deleted.worktree_id, original.worktree_id);
        assert_eq!(
            self.store()
                .get_worktree(&deleted.worktree_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorktreeStatus::Removed,
        );
        let events = self
            .store()
            .sandbox_events(&deleted.sandbox_id, 0, 100)
            .await
            .unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    &event.kind, SandboxEventKind::WorktreeRemoved { worktree_id, .. }
                        if worktree_id == &deleted.worktree_id
                ))
                .count(),
            1,
        );
        assert_eq!(
            events.iter().filter(|event| matches!(
                &event.kind, SandboxEventKind::AgentDeleted { agent_id } if agent_id == &deleted.id
            )).count(),
            1,
        );
        assert!(matches!(
            self.logs().await.last().unwrap().kind,
            AgentLogKind::Deleted
        ));
    }
}

fn assert_delete_custody(agent: &Agent) {
    assert_eq!(agent.status, AgentStatus::Deleting);
    let lease = agent.operation_lease().expect("active Delete custody");
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn retired_cleanup_requeues_a_known_read_failure_under_both_log_formats() {
    for segmented in [false, true] {
        let fixture = Fixture::new(segmented).await;
        let prefix = fixture.logs().await;
        assert_eq!(
            fixture.delete("original-delete").await,
            StatusCode::ACCEPTED
        );
        let owner = fixture.owner().await;
        let claim = fixture.claim(fixture.store(), &owner).await;
        assert_eq!(
            fixture.delete("duplicate-before-retirement").await,
            StatusCode::ACCEPTED
        );
        assert_eq!(fixture.stored().await, claim);
        let requests = fixture.scoped.harness.backend.requests().await;
        fixture
            .fail(1, doc! {"failCommands": ["find"], "errorCode": 2_i32})
            .await;
        let failed = fixture.seal().await;
        fixture.clear_fault().await;
        assert!(failed.is_err());
        assert_eq!(fixture.stored().await, claim);
        assert_eq!(fixture.logs().await, prefix);
        assert_eq!(
            fixture.retry(fixture.store(), &owner, &claim).await,
            Ok(TransitionOutcome::Applied)
        );
        let retry = fixture.stored().await;
        assert_eq!(retry.operation_lease(), claim.operation_lease());
        assert_eq!(retry.work.attempts, claim.work.attempts + 1);
        assert!(retry.work.ready_at > claim.work.ready_at);
        assert_eq!(fixture.logs().await, prefix);

        let outcome = fixture.seal().await.unwrap();
        assert_eq!(
            fixture.delete("duplicate-after-retirement").await,
            StatusCode::GONE
        );
        fixture.assert_terminal(&claim).await;
        assert_eq!(
            fixture.publish(outcome.receipt()).await,
            RetirementPublication::Pending
        );
        let harness = &fixture.scoped.harness;
        assert!(harness
            .adapter
            .runtime_inventory()
            .await
            .unwrap()
            .iter()
            .any(|runtime| runtime.sandbox_id == fixture.agent.sandbox_id.as_str()));
        harness.adapter.teardown(&harness.runtime).await.unwrap();
        harness.backend.set_inventory_unavailable(true);
        assert!(harness.adapter.runtime_inventory().await.is_err());
        assert_eq!(
            fixture.publish(outcome.receipt()).await,
            RetirementPublication::Pending
        );
        harness.backend.set_inventory_unavailable(false);
        assert!(harness
            .adapter
            .runtime_inventory()
            .await
            .unwrap()
            .iter()
            .all(|runtime| runtime.sandbox_id != fixture.agent.sandbox_id.as_str()));
        fixture.close_debts().await;
        assert!(matches!(
            fixture.publish(outcome.receipt()).await,
            RetirementPublication::Retired { .. }
        ));
        assert_eq!(fixture.scoped.harness.backend.requests().await, requests);
        assert!(fixture.logs().await.starts_with(&prefix));
        fixture.admin.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn retirement_publication_waits_for_archive_clearance() {
    use layer2_core::sandbox::retirement_archive::{
        RetirementArchiveReceipt, RetirementArchiveRequirement,
    };

    let fixture = Fixture::new(false).await;
    assert_eq!(
        fixture.delete("original-delete").await,
        StatusCode::ACCEPTED
    );
    let retirement = fixture.seal().await.unwrap();
    let receipt = retirement.receipt();
    let harness = &fixture.scoped.harness;
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    fixture.close_debts().await;
    let mut gate = RetirementArchiveRequirement {
        format: 1,
        operation_id: receipt.op_id.clone(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    };
    let requests = harness.backend.requests().await;
    let child = fixture.stored().await;
    for cleared in [false, true] {
        if cleared {
            gate.verified = Some(RetirementArchiveReceipt {
                manifest_sha256: "d".repeat(64),
                custody_sha256: "e".repeat(64),
                verification_sha256: "f".repeat(64),
            });
        }
        let result = fixture
            .admin
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": receipt.sandbox_id.as_str(), "owner": receipt.owner.as_str(),
                "status": "retiring", "op_lease.op_fence": receipt.op_fence as i64},
                doc! {"$set": {"record.lifecycle.retirement_archive":
                mongodb::bson::serialize_to_document(&gate).unwrap()},
                "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        let published = fixture.publish(receipt).await;
        if cleared {
            assert!(matches!(published, RetirementPublication::Retired { .. }));
        } else {
            assert_eq!(published, RetirementPublication::Pending);
        }
        assert_eq!(fixture.stored().await, child);
        assert_eq!(harness.backend.requests().await, requests);
    }
    fixture.assert_terminal(&fixture.agent).await;
    fixture.admin.drop().await.unwrap();
}
