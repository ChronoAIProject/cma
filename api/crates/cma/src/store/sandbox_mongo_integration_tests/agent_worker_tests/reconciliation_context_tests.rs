use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use layer2_core::agent_ownership::{OwnershipToken, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::ConversationInputSender;

use crate::sandbox::binding_lifecycle_test_support::{
    AgentWorker, AgentWorkerConfig, AgentWorkerDependencies, EmptyAgentSkillResolver,
};
use crate::sandbox::{LiveAgentRegistry, LiveAgentTarget};

mod cpu_profile;
mod eligibility_tests;
#[path = "failure_pacing_tests/mod.rs"]
mod failure_pacing_tests;
mod ownership_skip_tests;
pub(super) use ownership_skip_tests::manager;
mod transport_migration_tests;
mod validation_reuse_tests;

#[derive(Default)]
pub(crate) struct ReconnectAdapter {
    pub(crate) inputs: Arc<Mutex<Vec<layer3_adapter::ConversationInput>>>,
    streams: Mutex<Vec<tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>>>,
    fail_once: Mutex<Option<(String, layer3_adapter::AdapterError)>>,
    stalled_runtime: Option<String>,
    replay_stream: Option<uuid::Uuid>,
    replay_delay: Option<(String, std::time::Duration)>,
    missing_status: Option<String>,
}

#[async_trait::async_trait]
impl layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for ReconnectAdapter {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        layer3_adapter::AdapterCapabilities {
            conversation: true,
            ..Default::default()
        }
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        panic!("connection recovery cannot provision a runtime")
    }

    async fn inspect_runtime(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        assert_eq!(request.generation, 1);
        assert_eq!(
            request.handle.as_str(),
            format!("runtime-{}", request.spec.sandbox_id)
        );
        Ok(Some(layer3_adapter::RuntimeInspection {
            observation: layer3_adapter::RuntimeObservation {
                sandbox_id: request.spec.sandbox_id.clone(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.into(),
                lifecycle: layer3_adapter::RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            },
            status: (self.missing_status.as_deref() != Some(request.handle.as_str())).then(|| {
                layer3_adapter::RuntimeStatus {
                    agent_browser: false,
                    agent_filesystem: false,
                    agent_attachment_upload: false,
                    agent_skill_install: false,
                    agent_skill_upgrade: false,
                    agent_model_catalog: false,
                    exact_github_credential_route: false,
                    github_repository_scope: false,
                    sandbox_id: request.spec.sandbox_id.clone(),
                    generation: request.generation,
                    home_identity: request
                        .spec
                        .home_volume
                        .as_ref()
                        .unwrap()
                        .identity()
                        .unwrap(),
                    boot_id: "b".repeat(32),
                    installation_ready: true,
                    credential_ready: true,
                    restore_pending: false,
                    agent_processes: 1,
                    owner_watermark: None,
                }
            }),
        }))
    }

    async fn reconnect_agent(
        &self,
        handle: &layer3_adapter::RuntimeHandle,
        fence: u64,
        request: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation_id: &str,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        assert!(handle.as_str().starts_with("runtime-sbx_agent_work_"));
        assert_eq!(fence, 1);
        assert_eq!(request.operation_id, "a".repeat(64));
        assert_eq!(
            request.resume_conversation.as_deref(),
            Some(conversation_id)
        );
        if self.stalled_runtime.as_deref() == Some(handle.as_str()) {
            return std::future::pending().await;
        }
        if let Some(stream) = self.replay_stream {
            use layer3_adapter::{ContentBlock, ContentChunk, ConversationUpdate, SessionUpdate};
            let (acknowledge, mut acknowledged) = tokio::sync::mpsc::channel(1);
            let source = layer3_adapter::RuntimeOutputSource {
                stream_id: stream.to_string(),
                cursor: 1,
                native_conversation_id: conversation_id.into(),
                payload_sha256: "a".repeat(64),
            };
            let history = ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(
                ContentChunk::new(ContentBlock::from("already recorded reply")),
            ));
            updates
                .send(ConversationUpdate::RuntimeOutput {
                    receipt: layer3_adapter::RuntimeOutputReceipt::new(source.clone(), acknowledge),
                    update: Some(layer3_adapter::RuntimeOutputUpdate::new(
                        ConversationUpdate::WithoutPromptEvidence(Box::new(history)),
                        true,
                    )),
                })
                .await
                .unwrap();
            // A full retained journal cannot append a handshake reply until
            // AM commits and acknowledges an earlier receipt.
            assert_eq!(acknowledged.recv().await, Some(source));
        }
        if let Some((_, delay)) = self
            .replay_delay
            .as_ref()
            .filter(|(id, _)| id == handle.as_str())
        {
            tokio::time::sleep(*delay).await;
        }
        if let Some((_, error)) = self
            .fail_once
            .lock()
            .unwrap()
            .take_if(|(runtime, _)| runtime.as_str() == handle.as_str())
        {
            return Err(error);
        }
        self.streams.lock().unwrap().push(updates);
        let inputs = self.inputs.clone();
        Ok(layer3_adapter::ConversationChannel {
            input: ConversationInputSender::spawn(1, move |input| {
                inputs.lock().unwrap().push(input);
                async { Ok(()) }
            }),
            conversation_id: Some(conversation_id.into()),
        })
    }

    async fn resources(
        &self,
        _: &layer3_adapter::RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("connection recovery reads only the runtime identity")
    }

    async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("connection recovery cannot retire the runtime")
    }
}

pub(crate) async fn retained_connection_agent(
    store: &MongoSandboxStore,
    suffix: &str,
    status: AgentStatus,
) -> Agent {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{
        active_sandbox, insert_agent, ready_agent,
    };
    let mut parent = active_sandbox(&format!("sbx_agent_work_{suffix}"));
    parent.lifecycle.home = Some(Box::new(
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&parent.id),
    ));
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.boot_id = Some("b".repeat(32));
    let binding = runtime.clone();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut agent = ready_agent(&parent, &format!("agt_agent_work_{suffix}"));
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = workspace.id;
    worktree.owner = agent.owner.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_worktree(worktree).await.unwrap();
    agent.status = status;
    agent.conversation.active_turn =
        matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval)
            .then_some(agent.conversation.last_seq + 1);
    agent.hydrate_operation_fence(1);
    insert_agent(store, &agent, NOW).await;
    let result = store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {
                "op_lease": {"op_fence": 1_i64},
                "runtime_attachment": {
                    "version": 1_i64,
                    "runtime_id": binding.runtime_id,
                    "provision_generation": 1_i64,
                    "boot_id": binding.boot_id.unwrap(),
                    "rt_op_id": "a".repeat(64),
                    "authority_fence": 1_i64,
                    "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
                    "conversation_generation": 1_i64,
                    "stream_id": Bson::Null,
                }
            }},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );
    agent
}

async fn hold_retained_connection(store: &MongoSandboxStore, agent: &Agent) {
    use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
    use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

    let candidate = AgentConnectionRecoveryCandidate::from_agent(agent).unwrap();
    let now = SystemTime::now();
    let ConnectionRetryAdmission::Due(observed) =
        store.admit_connection_retry(&candidate, now).await.unwrap()
    else {
        panic!("eligible conversation must be due before its first refusal");
    };
    assert!(store
        .record_connection_retry(
            &observed,
            ConnectionRetryRefusal::RuntimeUnavailable,
            now,
            std::time::Duration::from_secs(60),
        )
        .await
        .unwrap());
    assert!(matches!(
        store.admit_connection_retry(&candidate, now).await.unwrap(),
        ConnectionRetryAdmission::PacedUntil(_)
    ));
}

fn assert_recording(registry: &LiveAgentRegistry, agent: &Agent) {
    let target = LiveAgentTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    };
    let recording = registry
        .published_attachment(&target)
        .expect("retained recording");
    assert_eq!(
        recording.identity().authority_fence,
        agent.operation_fence()
    );
    assert!(registry.recovery_attachment_is_active(&target, agent.operation_fence()));
}

fn records_under(registry: &LiveAgentRegistry, agent: &Agent, owner: &OwnershipToken) -> bool {
    let target = LiveAgentTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    };
    registry.owned_target_is_recording(&target, owner)
}

// These attached streams emit no updates. Keep their asynchronous checkpoint
// restoration separate from the reconciliation reads measured by this test.
struct IdleRecorder;

struct LocalReadiness(Arc<AtomicBool>);

#[async_trait::async_trait]
impl layer3_adapter::ConversationSettingsSupport for LocalReadiness {
    async fn system_prompt_supported(&self) -> bool {
        false
    }

    async fn managed_context_may_be_ready(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[async_trait::async_trait]
impl layer2_core::sandbox::AgentUpdateRecorder for IdleRecorder {
    async fn record_update(
        &self,
        _id: &AgentId,
        _generation: u64,
        _assembly: &mut layer2_core::sandbox::AgentMessageAssembly,
        _update: &layer3_adapter::ConversationUpdate,
        _at: String,
    ) -> Result<
        layer2_core::sandbox::AgentUpdateOutcome,
        layer2_core::sandbox::AgentConversationError,
    > {
        panic!("idle fixture must not emit runtime updates")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn context_discovery_defers_ineligible_reads_but_preserves_refresh_and_recovery() {
    Box::pin(context_discovery_contract(false)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn validation_reuse_preserves_context_refresh_and_runtime_readiness() {
    Box::pin(context_discovery_contract(true)).await;
}

async fn context_discovery_contract(reuse: bool) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let name = format!("cma_reconcile_context_{}", uuid::Uuid::new_v4().simple());
    let reads = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
    let captured = reads.clone();
    let observed_database = name.clone();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    // Command payload observation is confined to this tiny disposable fixture.
    // Production retains only numeric connection-pool monitoring.
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.db == observed_database && event.command.get_str("find").ok() == Some(AGENTS) {
                if let Ok(id) = event
                    .command
                    .get_document("filter")
                    .and_then(|filter| filter.get_str("_id"))
                {
                    *captured.lock().unwrap().entry(id.into()).or_default() += 1;
                }
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_agent_connection_observations(reuse),
    );
    let mut applied =
        retained_connection_agent(&store, "applied_context", AgentStatus::Ready).await;
    applied.conversation.managed_guidance_revision = 2;
    applied.revision += 1;
    replace_agent_fixture(&store, &applied).await;
    let mut pending =
        retained_connection_agent(&store, "pending_context", AgentStatus::Ready).await;
    let mut settings = pending.settings();
    settings.model = "model-a".into();
    pending.conversation.settings = Some(settings.clone());
    pending.revision += 1;
    replace_agent_fixture(&store, &pending).await;
    let unconfigured =
        retained_connection_agent(&store, "unconfigured_context", AgentStatus::Ready).await;
    let mut busy = retained_connection_agent(&store, "busy_context", AgentStatus::Working).await;
    busy.conversation.settings = Some(settings.clone());
    busy.revision += 1;
    replace_agent_fixture(&store, &busy).await;
    let mut detached =
        retained_connection_agent(&store, "detached_context", AgentStatus::Ready).await;
    detached.conversation.managed_guidance_revision = 2;
    detached.revision += 1;
    replace_agent_fixture(&store, &detached).await;
    let detached_busy =
        retained_connection_agent(&store, "detached_busy_context", AgentStatus::Working).await;
    let mut local_blocked =
        retained_connection_agent(&store, "local_blocked_context", AgentStatus::Ready).await;
    local_blocked.conversation.settings = Some(settings.clone());
    local_blocked.revision += 1;
    replace_agent_fixture(&store, &local_blocked).await;
    let mut unsupported =
        retained_connection_agent(&store, "unsupported_context", AgentStatus::Ready).await;
    unsupported.conversation.settings = Some(settings.clone());
    unsupported.revision += 1;
    replace_agent_fixture(&store, &unsupported).await;

    let (store, coordinator) = manager(&store, "reconcile-test").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let updates = DurableAgentUpdateRecorder::new(store.clone());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(ReconnectAdapter::default()),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: updates.clone(),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
        },
        AgentWorkerConfig::new("reconcile-test", "reconcile-test")
            .with_ownership(Some(coordinator.clone()))
            .with_managed_documents(true),
    );
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "reconcile-test",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let mut senders = Vec::new();
    let local_ready = Arc::new(AtomicBool::new(false));
    for agent in [
        &applied,
        &pending,
        &unconfigured,
        &busy,
        &local_blocked,
        &unsupported,
    ] {
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        senders.push(sender);
        let mut input = ConversationInputSender::spawn(1, |_| async { Ok(()) });
        if agent.id != unsupported.id {
            let ready = if agent.id == local_blocked.id {
                local_ready.clone()
            } else {
                Arc::new(AtomicBool::new(true))
            };
            input = input.with_settings_support(Arc::new(LocalReadiness(ready)));
        }
        let owner = coordinator
            .acquire_target(&layer2_core::agent_ownership::AgentPlacementTarget {
                agent_id: agent.id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        owner
            .run(async {
                let attachment = registry
                    .attach(
                        agent.id.clone(),
                        agent.conversation.conversation_id.clone().unwrap(),
                        agent.conversation.runtime_generation.unwrap(),
                        agent.operation_fence(),
                        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                        input,
                        receiver,
                        Arc::new(IdleRecorder),
                    )
                    .unwrap();
                registry.publish_and_activate(&attachment).unwrap();
            })
            .await
            .unwrap();
    }

    reads.lock().unwrap().clear();
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        2
    );
    let observed = reads.lock().unwrap().clone();
    assert_eq!(observed.get(applied.id.as_str()), None);
    assert_eq!(observed.get(unconfigured.id.as_str()), None);
    assert_eq!(observed.get(busy.id.as_str()), None);
    assert_eq!(observed.get(local_blocked.id.as_str()), None);
    assert_eq!(observed.get(unsupported.id.as_str()), None);
    assert!(
        observed
            .get(pending.id.as_str())
            .copied()
            .unwrap_or_default()
            > 0
    );
    assert!(
        observed
            .get(detached.id.as_str())
            .copied()
            .unwrap_or_default()
            > 0
    );
    assert_eq!(
        store.get_agent(&applied.id).await.unwrap(),
        Some(applied.clone())
    );
    let recovered = store.get_agent(&detached.id).await.unwrap().unwrap();
    assert_eq!(recovered, detached);
    assert_recording(&registry, &recovered);
    assert_eq!(recovered.conversation, detached.conversation);
    let recovered_busy = store.get_agent(&detached_busy.id).await.unwrap().unwrap();
    assert_eq!(recovered_busy, detached_busy);
    assert_recording(&registry, &recovered_busy);
    assert_eq!(recovered_busy.conversation, detached_busy.conversation);

    // Deferral is not cached: an owner model selection or settled turn becomes
    // eligible on the very next sweep and goes through the ordinary fresh read.
    let mut configured = unconfigured.clone();
    configured.conversation.settings = Some(settings);
    configured.revision += 1;
    replace_agent_fixture(&store, &configured).await;
    let mut settled = busy.clone();
    settled.status = AgentStatus::Ready;
    settled.conversation.active_turn = None;
    settled.revision += 1;
    replace_agent_fixture(&store, &settled).await;
    local_ready.store(true, Ordering::Release);
    reads.lock().unwrap().clear();
    connections
        .reconcile_in(&scope, SystemTime::now())
        .await
        .unwrap();
    let observed = reads.lock().unwrap().clone();
    for agent in [&configured, &settled, &local_blocked] {
        assert!(observed.get(agent.id.as_str()).copied().unwrap_or_default() > 0);
    }
    assert_eq!(observed.get(unsupported.id.as_str()), None);
    // A positive local hint cannot admit maintenance without the actual receipt.
    assert_eq!(
        store.get_agent(&local_blocked.id).await.unwrap(),
        Some(local_blocked.clone())
    );
    assert_eq!(
        store.get_agent(&configured.id).await.unwrap(),
        Some(configured)
    );
    assert_eq!(store.get_agent(&settled.id).await.unwrap(), Some(settled));

    // Neither direction is cached, and a locally deferred attachment still
    // recovers through the ordinary durable path after it disappears.
    local_ready.store(false, Ordering::Release);
    reads.lock().unwrap().clear();
    connections
        .reconcile_in(&scope, SystemTime::now())
        .await
        .unwrap();
    assert_eq!(reads.lock().unwrap().get(local_blocked.id.as_str()), None);
    registry.fence(
        &local_blocked.id,
        local_blocked.conversation.runtime_generation,
        local_blocked.operation_fence(),
    );
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        1
    );
    let recovered_local = store.get_agent(&local_blocked.id).await.unwrap().unwrap();
    assert_eq!(recovered_local, local_blocked);
    assert_recording(&registry, &recovered_local);
    assert_eq!(recovered_local.conversation, local_blocked.conversation);

    // A completed revision must not turn discovery into a partial, unchecked read.
    store
        .agents
        .update_one(
            doc! { "_id": applied.id.as_str() },
            doc! { "$set": { "last_seq": 999_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        connections.reconcile_in(&scope, SystemTime::now()).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}
