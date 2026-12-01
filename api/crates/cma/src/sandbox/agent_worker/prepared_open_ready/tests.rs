//! Exercise the real worker publication seam and Mongo authority after channel negotiation.
use super::*;
use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
use crate::sandbox::agent_worker::{AgentWorkerConfig, AgentWorkerDependencies};
use crate::sandbox::live_agents::LiveAgentRegistry;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentStore, WorkspaceStore};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder, FirstMessageRecord};
use layer3_adapter::{ConversationInputSender, ConversationUpdate, RuntimeHandle};
use std::sync::Arc;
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
    attachment: LiveAgentAttachment,
    evidence: RequestEvidence,
    _updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    sends: Arc<std::sync::atomic::AtomicUsize>,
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
            agent_resource_preparation: false,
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
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        let sends = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sent = sends.clone();
        let attachment = worker
            .dependencies
            .registry
            .attach(
                agent.id.clone(),
                agent.work.warm_conversation_id.clone().unwrap(),
                1,
                agent.work.lease.as_ref().unwrap().fence,
                agent.capabilities.clone(),
                ConversationInputSender::spawn(4, move |_| {
                    sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async { Ok(()) }
                }),
                receiver,
                worker.dependencies.updates.clone(),
            )
            .unwrap();
        let debt = &agent.work.cleanup_debt[0];
        let evidence = RequestEvidence {
            step: debt.step,
            operation_id: debt.operation_id.clone(),
            request_sha256: debt.request_sha256.clone(),
        };
        Self {
            client,
            name,
            store,
            worker,
            agent,
            context,
            attachment,
            evidence,
            _updates: sender,
            sends,
        }
    }
    async fn publish(&self) -> Result<bool, SandboxStoreError> {
        let now = SystemTime::UNIX_EPOCH
            + std::time::Duration::from_secs(
                layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap(),
            );
        self.worker
            .publish_prepared_open_ready(
                &self.agent,
                &self.context,
                &self.evidence,
                &self.attachment,
                now,
            )
            .await
    }
    async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_preserves_first_message_race_and_staged_channel() {
    let fixture = Fixture::new().await;
    let mut changed = fixture.agent.clone();
    let previous = changed.revision;
    changed.conversation.first_message = Some(
        FirstMessageRecord::new(
            &changed.creation_key,
            "first prompt",
            "2026-09-05T00:00:00Z",
        )
        .unwrap(),
    );
    changed.revision += 1;
    fixture
        .store
        .save_agent(previous, changed.clone())
        .await
        .unwrap();
    assert!(fixture.publish().await.unwrap());
    let ready = fixture
        .store
        .get_agent(&fixture.agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work.step, AgentWorkStep::PublishConnection);
    assert_eq!(ready.title, changed.title);
    assert_eq!(
        ready.conversation.first_message,
        changed.conversation.first_message
    );
    let identity = fixture.attachment.identity();
    let target = LiveAgentTarget {
        agent_id: ready.id,
        conversation_id: identity.conversation_id,
        runtime_generation: identity.runtime_generation,
    };
    assert!(fixture
        .worker
        .dependencies
        .registry
        .target_is_staged(&target));
    assert!(!fixture
        .worker
        .dependencies
        .registry
        .target_is_attached(&target));
    assert!(!fixture
        .worker
        .dependencies
        .registry
        .published_target_is_attached(&target));
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_missing_staged_channel_keeps_open_intent_recoverable() {
    let fixture = Fixture::new().await;
    fixture
        .worker
        .dependencies
        .registry
        .rollback(&fixture.attachment);
    assert!(matches!(
        fixture.publish().await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        fixture
            .store
            .get_agent(&fixture.agent.id)
            .await
            .unwrap()
            .unwrap(),
        fixture.agent
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_parent_race_refuses_publication_and_attachment_can_roll_back() {
    let fixture = Fixture::new().await;
    let mut changed = fixture.context.workspace.clone();
    changed.revision += 1;
    fixture
        .store
        .save_workspace(fixture.context.workspace.revision, changed)
        .await
        .unwrap();
    assert!(matches!(
        fixture.publish().await,
        Err(SandboxStoreError::Conflict)
    ));
    fixture
        .worker
        .dependencies
        .registry
        .rollback(&fixture.attachment);
    let identity = fixture.attachment.identity();
    let target = LiveAgentTarget {
        agent_id: fixture.agent.id.clone(),
        conversation_id: identity.conversation_id,
        runtime_generation: 1,
    };
    assert!(!fixture
        .worker
        .dependencies
        .registry
        .target_is_staged(&target));
    assert!(!fixture
        .worker
        .dependencies
        .registry
        .target_is_attached(&target));
    assert_eq!(
        fixture
            .store
            .get_agent(&fixture.agent.id)
            .await
            .unwrap()
            .unwrap(),
        fixture.agent
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_parent_conflict_retains_completed_open_without_waiting_for_lease_expiry() {
    let fixture = Fixture::new().await;
    // Keep preparation eligibility intact while making the observed parent
    // snapshot stale, so the atomic publication reaches its Conflict fence.
    let mut changed = fixture.context.workspace.clone();
    changed.revision += 1;
    fixture
        .store
        .save_workspace(fixture.context.workspace.revision, changed)
        .await
        .unwrap();
    assert!(matches!(
        fixture.publish().await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        fixture
            .store
            .get_agent(&fixture.agent.id)
            .await
            .unwrap()
            .unwrap(),
        fixture.agent
    );
    let request = layer3_adapter::AgentOpenRequest::new(
        format!("agent:{}:open:v1", fixture.agent.id),
        crate::sandbox::runtime_options(
            &fixture.agent,
            &fixture.context.sandbox,
            &fixture.context.worktree,
        ),
        None,
    );
    assert_eq!(request.operation_id, fixture.evidence.operation_id);
    assert_eq!(request.request_sha256, fixture.evidence.request_sha256);
    let now = SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap(),
        );
    fixture
        .worker
        .retain_completed_open_after_conflict(
            &fixture.agent,
            &fixture.context.sandbox,
            &request,
            &fixture.attachment,
            now,
        )
        .await
        .unwrap();
    let pending = fixture
        .store
        .get_agent(&fixture.agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.status, AgentStatus::Starting);
    assert_eq!(pending.work.step, AgentWorkStep::PublishReady);
    assert!(pending.work.lease.is_none());
    assert!(pending.work.cleanup_debt.is_empty());
    assert_eq!(pending.work.receipts.len(), 3);
    assert_eq!(
        pending.conversation.conversation_id,
        fixture.agent.work.warm_conversation_id
    );
    let identity = fixture.attachment.identity();
    assert!(fixture
        .worker
        .dependencies
        .registry
        .staged_attachment(
            &LiveAgentTarget {
                agent_id: pending.id,
                conversation_id: identity.conversation_id,
                runtime_generation: identity.runtime_generation,
            },
            identity.authority_fence
        )
        .unwrap()
        .is_some());
    fixture.cleanup().await;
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

struct PreparedTransferFixture {
    database: mongodb::Database,
    store: MongoSandboxStore,
    custody: Arc<crate::store::MongoSandboxCredentialStore>,
    operation: crate::sandbox::worker::fenced_timeout::OperationContext,
    parent: layer2_core::sandbox::Sandbox,
    lineage: crate::sandbox::worker::native_create::PreparedCreateLineage,
    credential: layer2_core::sandbox::SandboxCredentialAuthority,
    result: layer3_adapter::wire::v4::PrepareAgentResourcesResponse,
    agent_id: layer2_core::AgentId,
    at: String,
}

impl PreparedTransferFixture {
    async fn new() -> Self {
        use crate::sandbox::credential::tests::RoutedCredentialProvider;
        use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
        use layer2_core::sandbox::SandboxStatus;
        use layer3_adapter::wire::v4::{
            PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
        };

        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let name = format!("cma_c3d_transfer_{}", uuid::Uuid::new_v4().simple());
        let database = client.database(&name);
        let mut profiles = crate::store::MongoProfileStore::open(&client, &name)
            .await
            .unwrap();
        profiles
            .seed_default_profiles(
                &crate::store::default_profiles::DefaultProfileSpec {
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    agent_model: "fixture-model".into(),
                    agent_effort: ThinkingEffort::High,
                },
                ProfileCapacityBounds {
                    min_cpu_millis: 100,
                    max_cpu_millis: 8_000,
                    min_memory_mib: 128,
                    max_memory_mib: 16_384,
                },
                &[],
            )
            .await
            .unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let (_, mut admitted, _, _) =
            crate::sandbox::agent_worker_tests::context_overlap_fixture::parents().await;
        admitted.status = SandboxStatus::Provisioning;
        admitted.credential.current = None;
        admitted.credential.pending = None;
        admitted.credential.delivered = false;
        admitted.credential.key_generation = 0;
        let admitted = store.claimed_prepared_create_fixture(admitted).await;
        let at = layer2_core::now_rfc3339();
        let operation = store
            .stage_prepared_create_fixture(&admitted, &at, true)
            .await;
        let parent = store
            .read_executing_create(&operation)
            .await
            .unwrap()
            .unwrap();
        let lineage = store
            .read_owned_prepared_create(&parent)
            .await
            .unwrap()
            .unwrap();
        let material = provider
            .controller
            .issue_for_create(&custody, &parent, &operation, SystemTime::now())
            .await
            .unwrap();
        let workspace = &lineage.reserved.workspaces[0];
        let member = &workspace.agents[0];
        let agent_id = member.id.clone();
        let result = PrepareAgentResourcesResponse::new(
            operation.lease.op_fence,
            PrepareAgentResourcesReceipt {
                rt_op_id: operation
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .to_string(),
                resources: PreparedAgentResources {
                    agent_id: layer3_adapter::AgentSlot::new(agent_id.as_str()),
                    worktree_path: "/home/cma/workspace/.worktrees/wt-1".into(),
                    branch: crate::sandbox::native_prepared::prepared_worktree_branch(
                        parent.id.as_str(),
                    ),
                    base_commit: workspace.resolved_commit.clone().unwrap(),
                    home: format!("/home/cma/.cma/agents/{agent_id}/home"),
                },
                conversation_id: layer3_adapter::ConversationId::new(
                    member.conversation_id.as_deref().unwrap(),
                ),
                output_stream_id: uuid::Uuid::from_u128(1),
            },
        );
        Self {
            database,
            store,
            custody,
            operation,
            parent,
            lineage,
            credential: material.authority,
            result,
            agent_id,
            at,
        }
    }

    fn result(&self) -> crate::sandbox::worker::native_create::PreparedCreateReceipt {
        crate::sandbox::worker::native_create::PreparedCreateReceipt {
            parent: self.parent.clone(),
            lineage: self.lineage.clone(),
            credential: self.credential.clone(),
            resources: self.result.clone(),
        }
    }

    async fn command(&self) -> mongodb::bson::Document {
        use mongodb::bson::{doc, Document};

        let commands = self.database.collection::<Document>("agent_commands");
        let filter = doc! {"agent_id": self.agent_id.as_str()};
        assert_eq!(commands.count_documents(filter.clone()).await.unwrap(), 1);
        commands.find_one(filter).await.unwrap().unwrap()
    }
}
