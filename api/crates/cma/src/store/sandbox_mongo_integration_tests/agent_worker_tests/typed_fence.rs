//! The worker publication root must retain typed ownership failures. Native
//! effects precede this pure transaction; their durable receipts stay exact.
use super::publication_tests::prepare_startup_ready;
use super::*;
use crate::store::agent_worker_transaction::startup_transaction::WRITE_CONFLICT;
use layer2_core::agent_ownership::{Authority, OwnershipStore, STORE_DEADLINE_MS};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady};
use std::time::Duration;

mod fixture;
use fixture::{assert_attempts, Fixture};

struct Publication {
    fixture: Fixture,
    authority: Arc<Authority>,
    claim: AgentStartupClaim,
    proof: AgentStartupReady,
    published_at: String,
    initial_logs: Vec<layer2_core::sandbox::AgentLogEntry>,
    initial_events: Vec<layer2_core::sandbox::SandboxEvent>,
}

impl Publication {
    async fn new() -> Self {
        let mut fixture = Fixture::new().await;
        let mut claim = claim_startup_fixture(&fixture.store, "typed").await;
        let authority = fixture.own(&claim.agent.id).await;
        claim
            .lease
            .owner_member
            .clone_from(&authority.token.instance_id);
        claim.lease.lease_until_ms = claim.lease.deadline_at_ms;
        claim.receiver_epoch = Some(authority.token.epoch);
        claim
            .agent
            .hydrate_operation_lease(Some(claim.lease.clone()));
        assert_eq!(
            fixture
                .store
                .agents
                .update_one(
                    doc! {"_id": claim.agent.id.as_str(), "op_lease.op_id": &claim.lease.op_id},
                    doc! {"$set": {
                        "op_lease": mongodb::bson::serialize_to_document(&claim.lease).unwrap(),
                        "startup_receiver_epoch": i64::try_from(authority.token.epoch).unwrap(),
                    }},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
        let proof = prepare_startup_ready(&fixture.store, &claim, "completed-native-open").await;
        let initial_logs = fixture
            .store
            .agent_log(&claim.agent.id, 0, 10)
            .await
            .unwrap();
        let initial_events = fixture
            .store
            .sandbox_events(&claim.agent.sandbox_id, 0, 10)
            .await
            .unwrap();
        assert_eq!(initial_logs.len() as u64, claim.agent.conversation.last_seq);
        Self {
            initial_logs,
            initial_events,
            fixture,
            authority,
            claim,
            proof,
            published_at: layer2_core::now_rfc3339(),
        }
    }

    async fn publish(&self) -> Result<AgentStartupPublication, SandboxStoreError> {
        tokio::time::timeout(
            Duration::from_secs(20),
            self.authority.run(self.fixture.store.publish_startup_ready(
                &self.claim,
                &self.proof,
                &self.published_at,
            )),
        )
        .await
        .expect("publication retry budget must remain bounded")
        .expect("local ownership token is still current")
    }

    async fn verify(&self, committed: bool, commands: &[Document], attempts: usize) {
        assert_attempts(commands, attempts);
        let before = &self.claim.agent;
        let agent = self
            .fixture
            .store
            .get_agent(&before.id)
            .await
            .unwrap()
            .unwrap();
        let worktree = self
            .fixture
            .store
            .get_worktree(&before.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let logs = self
            .fixture
            .store
            .agent_log(&before.id, 0, 10)
            .await
            .unwrap();
        let events = self
            .fixture
            .store
            .sandbox_events(&before.sandbox_id, 0, 10)
            .await
            .unwrap();
        assert_eq!(
            agent.work.receipts, before.work.receipts,
            "native effect receipts cannot be replayed or replaced"
        );
        let logs = logs
            .strip_prefix(self.initial_logs.as_slice())
            .expect("admission logs must remain unchanged");
        let events = events
            .strip_prefix(self.initial_events.as_slice())
            .expect("admission events must remain unchanged");
        if committed {
            assert_eq!(agent.revision, before.revision + 1);
            assert_eq!(agent.status, AgentStatus::Ready);
            assert_eq!(
                agent.conversation.conversation_id.as_deref(),
                Some(self.proof.conversation_id.as_str())
            );
            assert_eq!(
                agent.conversation.runtime_generation,
                Some(self.proof.runtime_generation)
            );
            assert_eq!(agent.operation_fence(), self.claim.lease.op_fence);
            assert_eq!(
                agent.work.original_open.as_ref().unwrap().request_sha256,
                self.proof.open_request_sha256
            );
            assert_eq!(worktree.status, WorktreeStatus::Ready);
            assert_eq!(worktree.revision, self.claim.worktree.revision + 1);
            assert_eq!(worktree.branch, self.proof.worktree_branch);
            assert_eq!(worktree.base_commit, self.proof.worktree_base_commit);
            assert_eq!(
                logs.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
                [
                    before.conversation.last_seq + 1,
                    before.conversation.last_seq + 2
                ]
            );
            assert_eq!(
                logs.iter()
                    .map(|entry| entry.kind.clone())
                    .collect::<Vec<_>>(),
                [
                    AgentLogKind::ConversationOpened {
                        conversation_id: self.proof.conversation_id.clone(),
                        runtime_generation: self.proof.runtime_generation,
                    },
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Starting,
                        to: AgentStatus::Ready
                    },
                ]
            );
            assert_eq!(events.len(), 1);
            assert_eq!(
                events[0].kind,
                SandboxEventKind::AgentStatusChanged {
                    agent_id: before.id.clone(),
                    from: AgentStatus::Starting,
                    to: AgentStatus::Ready,
                }
            );
        } else {
            assert_eq!(&agent, before, "failed fence cannot publish Agent state");
            assert_eq!(
                worktree, self.claim.worktree,
                "failed fence cannot publish Worktree state"
            );
            assert!(
                logs.is_empty(),
                "failed fence cannot append conversation logs"
            );
            assert!(
                events.is_empty(),
                "failed fence cannot append sandbox events"
            );
        }
        let starts: Vec<_> = commands
            .iter()
            .filter(|c| c.get_bool("startTransaction").is_ok_and(|value| value))
            .collect();
        assert!(
            starts
                .iter()
                .all(|c| c.get_str("find").is_ok_and(|value| value == "agents")),
            "every retry must freshly read the Agent before fencing"
        );
    }
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn worker_publication_fence_known_abort_retries_fresh_snapshot() {
    let p = Publication::new().await;
    p.fixture.arm(1, &["TransientTransactionError"], 0).await;
    let result = p.publish().await;
    let (hits, commands) = p.fixture.clear().await;
    // Read back before dropping, but clean up even when the old adapter fails.
    p.verify(true, &commands, 2).await;
    p.fixture.cleanup().await;
    assert_eq!(hits, 1);
    assert_eq!(result, Ok(AgentStartupPublication::Committed));
}

async fn refused(
    labels: &[&str],
    delay_ms: u64,
    attempts: usize,
) -> Result<AgentStartupPublication, SandboxStoreError> {
    let p = Publication::new().await;
    p.fixture.arm(attempts, labels, delay_ms).await;
    let result = p.publish().await;
    let (hits, commands) = p.fixture.clear().await;
    p.verify(false, &commands, attempts).await;
    p.fixture.cleanup().await;
    assert_eq!(hits, attempts);
    result
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn worker_publication_fence_exhaustion_is_bounded_without_partial_effects() {
    // Startup retries against a deadline. Confirm one abort and hold the
    // second update past the remaining budget, so a third would commit.
    let error = refused(&["TransientTransactionError"], STORE_DEADLINE_MS * 2 / 3, 2).await;
    assert_eq!(
        error,
        Err(SandboxStoreError::Unavailable(WRITE_CONFLICT.into()))
    );
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn worker_publication_fence_unknown_label_never_retries() {
    let error = refused(&["UnknownTransactionCommitResult"], 0, 1).await;
    assert!(matches!(error, Err(SandboxStoreError::Unavailable(_))));
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn worker_publication_fence_unknown_dominates_both_labels() {
    let error = refused(
        &[
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
        0,
        1,
    )
    .await;
    assert!(matches!(error, Err(SandboxStoreError::Unavailable(_))));
}

#[tokio::test]
#[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
async fn worker_publication_fence_stale_epoch_after_abort_never_publishes() {
    let p = Publication::new().await;
    p.fixture
        .arm(1, &["TransientTransactionError"], STORE_DEADLINE_MS / 2)
        .await;
    let (result, ()) = tokio::join!(p.publish(), p.fixture.takeover(&p.authority));
    let (hits, commands) = p.fixture.clear().await;
    let owner = p
        .fixture
        .owners
        .owner(&p.claim.agent.id)
        .await
        .unwrap()
        .unwrap();
    p.verify(false, &commands, 2).await;
    p.fixture.cleanup().await;
    assert_eq!(hits, 1);
    assert_eq!(result, Ok(AgentStartupPublication::Superseded));
    assert!(owner.token.epoch > p.authority.token.epoch);
    assert_eq!(owner.token.instance_id, "m3-successor");
}
