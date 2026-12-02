//! Exercise the real worker publication seam and Mongo authority after channel negotiation.
use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
use crate::sandbox::agent_worker::support::AgentContext;
use crate::sandbox::agent_worker::AgentWorker;
use crate::sandbox::agent_worker::{AgentWorkerConfig, AgentWorkerDependencies};
use crate::sandbox::live_agents::LiveAgentRegistry;
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentStore, WorkspaceStore};
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkerStore, PreparedAgentOpenContext, SandboxStoreError,
    VersionedWorktree,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentTitle, AgentTitleStore, SandboxEventKind,
    SetAgentTitleOutcome, WorktreeStatus,
};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder, FirstMessageRecord};
use layer3_adapter::{ConversationInputSender, ConversationUpdate, RuntimeHandle};
use std::sync::Arc;
use std::time::SystemTime;
mod connection;
mod publication_contention;
mod runtime;

struct Fixture {
    client: mongodb::Client,
    name: String,
    store: Arc<MongoSandboxStore>,
    worker: Arc<AgentWorker>,
    agent: Agent,
    context: AgentContext,
}

impl Fixture {
    async fn new() -> Self {
        Self::with_app(None).await
    }
    async fn with_app(app: Option<String>) -> Self {
        Self::with_adoption(app, false).await
    }
    async fn with_adoption(app: Option<String>, enabled: bool) -> Self {
        let key = if app.is_some() {
            "CHRONO_TEST_MONGODB_FAILPOINT_URI"
        } else {
            "CHRONO_TEST_MONGODB_URI"
        };
        let uri = std::env::var(key).expect("disposable replica set");
        let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
        options.app_name = app;
        Self::with_mongo_options(options, enabled).await
    }
    async fn with_mongo_options(options: mongodb::options::ClientOptions, enabled: bool) -> Self {
        let client = mongodb::Client::with_options(options).unwrap();
        let name = format!("cma_open_ready_worker_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .with_segment_adoption_enabled(enabled),
        );
        let (agent, sandbox, workspace, worktree) =
            crate::store::native_prepared::tests::open_ready_fixture::hierarchy(&store).await;
        let runtime = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
        let context = AgentContext {
            sandbox,
            workspace,
            worktree,
            runtime,
        };
        let registry = Arc::new(LiveAgentRegistry::default());
        let updates = DurableAgentUpdateRecorder::new(store.clone());
        let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
        let worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: store.clone(),
                adapter: Arc::new(adapter),
                skills: Arc::new(EmptyAgentSkillResolver),
                registry: registry.clone(),
                updates,
                operations: AgentOperationService::new(store.clone(), registry),
            },
            AgentWorkerConfig::new("open-worker", "test"),
        );
        Self {
            client,
            name,
            store,
            worker,
            agent,
            context,
        }
    }
    async fn publish(&self) -> Result<bool, SandboxStoreError> {
        let observed = PreparedAgentOpenContext {
            sandbox: self.context.sandbox.clone(),
            workspace: self.context.workspace.clone(),
            worktree: self.context.worktree.clone(),
        };
        let (mutation, proof) =
            MongoSandboxStore::prepared_open_test_publication(&self.agent, &observed.worktree);
        self.store
            .commit_prepared_agent_open_ready(mutation, observed, &proof)
            .await
    }

    async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

use crate::sandbox::agent_worker::prepared_replay::transfer_fixture::PreparedTransferFixture;
fn retained_ready_proposal(
    claimed: &Agent,
    worktree: &layer2_core::sandbox::Worktree,
    at: &str,
) -> AgentWorkMutation {
    let mut next = claimed.clone();
    let lease = claimed.work.lease.as_ref().unwrap();
    if let Some(debt) = next.work.cleanup_debt.pop() {
        next.work
            .receipts
            .push(layer2_core::sandbox::AgentWorkReceipt {
                effect: debt.effect,
                operation_id: debt.operation_id,
                request_sha256: debt.request_sha256,
                completed_at: at.to_owned(),
            });
    }
    let conversation_id = next.work.warm_conversation_id.clone().unwrap();
    next.conversation.conversation_id = Some(conversation_id.clone());
    next.conversation.runtime_generation = Some(1);
    assert!(next.work.owns(&lease.holder, lease.fence));
    next.work.settle(at.to_owned());
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .unwrap();
    let mut tree = worktree.clone();
    tree.transition(WorktreeStatus::Ready).unwrap();
    let logs = vec![
        AgentLogKind::ConversationOpened {
            conversation_id,
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    next.conversation.last_seq += u64::try_from(logs.len()).unwrap();
    AgentWorkMutation {
        expected_agent_revision: claimed.revision,
        holder: lease.holder.clone(),
        fence: lease.fence,
        appended_at: at.to_owned(),
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: claimed.id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        }),
        agent: next,
        worktree: Some(VersionedWorktree {
            expected_revision: worktree.revision,
            worktree: tree,
        }),
        agent_logs: logs,
    }
}

use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture as ScopedStartupFixture;
use crate::sandbox::lifecycle_failure::LifecycleTaskFailure;
use layer2_core::AgentId;
use mongodb::bson::{doc, Document};

struct HeldOpen {
    conversation: String,
    release: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<StartupTestResult>,
}

type StartupTestResult = Result<Option<ScheduleOutcome>, LifecycleTaskFailure>;

impl HeldOpen {
    async fn begin(fixture: &Arc<ScopedStartupFixture>, agent: &Agent) -> Self {
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (opened, release) = fixture.pause_open_reply(key.as_str());
        let mut task = tokio::spawn({
            let fixture = fixture.clone();
            let id = agent.id.clone();
            async move { fixture.try_run_startup_if_due(&id).await }
        });
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            tokio::select! {
                outcome = opened => outcome.expect("original Open completed at the receiver"),
                outcome = &mut task => panic!("startup ended before Open: {outcome:?}"),
            }
        })
        .await
        .expect("original Open reached the receiver");
        let snapshot = fixture.runtime_snapshot().await;
        let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
        assert_eq!(snapshot.agents.len(), 1);
        let conversation = snapshot.agents[&slot].to_string();
        Self {
            conversation,
            release,
            task,
        }
    }

    fn target(&self, id: &AgentId) -> LiveAgentTarget {
        LiveAgentTarget {
            agent_id: id.clone(),
            conversation_id: self.conversation.clone(),
            runtime_generation: 1,
        }
    }

    async fn finish(self) -> StartupTestResult {
        self.release.send(()).unwrap();
        self.task.await.unwrap()
    }
}

async fn scoped_startup() -> Arc<ScopedStartupFixture> {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    Arc::new(ScopedStartupFixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await)
}

async fn startup_row(fixture: &ScopedStartupFixture, id: &AgentId) -> Document {
    fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": id.as_str() })
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_preserves_first_message_race_and_staged_channel() {
    let fixture = scoped_startup().await;
    let agent = fixture
        .admit("retained-open-with-input", Some("first prompt"))
        .await;
    let original = fixture.command(&agent).await.unwrap();
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    let mut current = fixture.stored(&agent.id).await;
    assert_eq!(current.status, AgentStatus::Starting);
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.command(&agent).await.unwrap(), original);
    // Owner titles use their own store, which records the title history event.
    let title = AgentTitle::new("Owner title during Open").unwrap();
    assert_eq!(
        fixture
            .store()
            .set_user_agent_title(&agent.id, &title, layer2_core::now_rfc3339())
            .await
            .unwrap(),
        SetAgentTitleOutcome::Set
    );
    let edited = fixture.stored(&agent.id).await;
    assert_eq!(edited.title.as_deref(), Some(title.as_str()));
    assert_eq!(edited.revision, current.revision + 1);
    assert_eq!(
        edited.conversation.last_seq,
        current.conversation.last_seq + 1
    );
    current = edited;
    let outcome = opening.finish().await;
    let observed = fixture.stored(&agent.id).await;
    let ready = if observed.status == AgentStatus::Ready {
        assert!(matches!(outcome, Ok(Some(ScheduleOutcome::Completed))));
        observed
    } else {
        assert_eq!(observed.status, AgentStatus::Starting);
        assert!(!fixture.is_attached(&target));
        assert_eq!(fixture.command(&agent).await.unwrap(), original);
        let held = fixture.admitted_lease(&agent.id).await;
        let expired = mongodb::bson::DateTime::now().timestamp_millis() - 1;
        let written = fixture
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {
                    "_id": agent.id.as_str(),
                    "op_lease.op_id": &held.op_id,
                    "op_lease.op_fence": i64::try_from(held.op_fence).unwrap(),
                },
                doc! { "$set": { "op_lease.lease_until_ms": expired } },
            )
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);
        assert_eq!(
            fixture.run_startup(&agent.id).await,
            ScheduleOutcome::Completed
        );
        fixture.stored(&agent.id).await
    };
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.title, current.title);
    assert_eq!(
        ready.conversation.first_message,
        current.conversation.first_message
    );
    assert_eq!(
        ready.conversation.conversation_id,
        Some(target.conversation_id.clone())
    );
    let queued = fixture.command(&agent).await.unwrap();
    assert_eq!(queued.get("_id"), original.get("_id"));
    assert_eq!(queued.get_str("status").unwrap(), "queued");
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.runtime_snapshot().await.agents.len(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_missing_staged_channel_keeps_open_intent_recoverable() {
    let fixture = scoped_startup().await;
    let agent = fixture
        .admit("retained-open-missing-channel", Some("stay pending"))
        .await;
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    let before = startup_row(&fixture, &agent.id).await;
    let pin = before.get_document("startup_open_payload").unwrap();
    let input = fixture.command(&agent).await.unwrap();
    opening.task.abort();
    assert!(opening.task.await.unwrap_err().is_cancelled());
    drop(opening.release);

    let pending = fixture.stored(&agent.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.conversation.conversation_id.is_none());
    assert!(!fixture.is_attached(&target));
    let after = startup_row(&fixture, &agent.id).await;
    assert_eq!(after.get_document("startup_open_payload").unwrap(), pin);
    assert!(after.get("startup_ready_receipt").is_none());
    assert_eq!(fixture.command(&agent).await.unwrap(), input);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_parent_race_refuses_publication_and_attachment_can_roll_back() {
    let fixture = scoped_startup().await;
    let agent = fixture
        .admit("retained-open-stale-workspace", Some("stay pending"))
        .await;
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    let original = fixture.command(&agent).await.unwrap();
    let mut workspace = fixture
        .store()
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let revision = workspace.revision;
    let previous = workspace.resolved_commit.replace("e".repeat(40));
    assert_ne!(workspace.resolved_commit, previous);
    workspace.revision += 1;
    fixture
        .store()
        .save_workspace(revision, workspace)
        .await
        .unwrap();
    assert!(!matches!(
        opening.finish().await,
        Ok(Some(ScheduleOutcome::Completed))
    ));
    let pending = fixture.stored(&agent.id).await;
    assert_ne!(pending.status, AgentStatus::Ready);
    assert!(pending.conversation.conversation_id.is_none());
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.command(&agent).await.unwrap(), original);
    assert!(startup_row(&fixture, &agent.id)
        .await
        .get("startup_ready_receipt")
        .is_none());
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_parent_conflict_retains_completed_open_without_waiting_for_lease_expiry() {
    let fixture = scoped_startup().await;
    let agent = fixture.admit("retained-open-parent-metadata", None).await;
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    let before = startup_row(&fixture, &agent.id).await;
    let mut workspace = fixture
        .store()
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let revision = workspace.revision;
    workspace.revision += 1;
    fixture
        .store()
        .save_workspace(revision, workspace)
        .await
        .unwrap();
    assert!(matches!(
        opening.finish().await,
        Ok(Some(ScheduleOutcome::Completed))
    ));
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    assert_eq!(
        ready.conversation.conversation_id,
        Some(target.conversation_id.clone())
    );
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.open_calls(), 1);
    let row = startup_row(&fixture, &agent.id).await;
    let witness = row.get_document("startup_ready_receipt").unwrap();
    assert_eq!(
        witness.get_i64("originating_fence").unwrap(),
        before
            .get_document("op_lease")
            .unwrap()
            .get_i64("op_fence")
            .unwrap()
    );
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3d_prepared_transfer_replay_keeps_original_claim_and_prompt() {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use mongodb::bson::{doc, Document};

    let fixture = PreparedTransferFixture::new().await;
    let initial = fixture.command().await;
    let source = fixture
        .store
        .read_rollback_startup(&fixture.parent)
        .await
        .unwrap();
    let original = source
        .receipt
        .as_ref()
        .expect("original first-command receipt");
    assert_eq!(initial.get_str("status").unwrap(), "pending_startup");
    assert_eq!(
        initial.get_str("_id").unwrap(),
        original.envelope.command_id.as_str()
    );

    assert_eq!(
        fixture
            .store
            .commit_prepared_create(
                &fixture.operation,
                &fixture.custody,
                fixture.result(),
                &fixture.at,
            )
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let published = fixture.command().await;
    assert_eq!(published.get("_id"), initial.get("_id"));
    assert_eq!(published.get_str("status").unwrap(), "queued");
    assert_eq!(
        published.get_i64("startup_release_fence").unwrap(),
        i64::try_from(source.lease.op_fence).unwrap(),
    );
    let child = fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! {"_id": fixture.agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        child.get_str("status").unwrap(),
        AgentStatus::Ready.as_str()
    );
    let attachment = child.get_document("runtime_attachment").unwrap();
    assert_eq!(
        attachment.get_str("rt_op_id").unwrap(),
        fixture.result.receipt.rt_op_id
    );
    assert_eq!(
        attachment.get_i64("authority_fence").unwrap(),
        i64::try_from(fixture.operation.lease.op_fence).unwrap(),
    );
    assert_eq!(
        attachment.get_str("conversation_id").unwrap(),
        fixture.result.receipt.conversation_id.0.as_ref()
    );
    assert_eq!(
        attachment.get_str("stream_id").unwrap(),
        fixture.result.receipt.output_stream_id.to_string()
    );

    assert_eq!(
        fixture
            .store
            .commit_prepared_create(
                &fixture.operation,
                &fixture.custody,
                fixture.result(),
                &fixture.at,
            )
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(fixture.command().await, published);
    assert_eq!(
        fixture
            .database
            .collection::<Document>("agents")
            .find_one(doc! {"_id": fixture.agent_id.as_str()},)
            .await
            .unwrap()
            .unwrap(),
        child
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3d_stale_skill_or_prepared_result_cannot_publish() {
    let fixture = PreparedTransferFixture::new().await;
    let initial = fixture.command().await;
    let before = fixture
        .store
        .get_agent(&fixture.agent_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.get_str("status").unwrap(), "pending_startup");
    assert_eq!(before.status, AgentStatus::Starting);

    let mut stale = fixture.result();
    stale.resources.receipt.conversation_id =
        layer3_adapter::ConversationId::new("unrelated-prepared-conversation");
    assert_eq!(
        fixture
            .store
            .commit_prepared_create(&fixture.operation, &fixture.custody, stale, &fixture.at,)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(fixture.command().await, initial);
    assert_eq!(
        fixture.store.get_agent(&fixture.agent_id).await.unwrap(),
        Some(before)
    );
    fixture.database.drop().await.unwrap();
}
