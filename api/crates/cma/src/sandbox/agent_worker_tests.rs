use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, SkillRef, SkillSource, ThinkingEffort,
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore as _, AgentControlStore as _,
    AgentControlTarget, AgentConversationMutation, AgentConversationStore as _, AgentDeleteRequest,
    AgentLogStore as _, AgentStore as _, AgentWorkerStore as _, SandboxEventStore as _,
    SandboxStore as _, WorkspaceStore as _, WorktreeStore as _,
};
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentOrigin, AgentRuntimeError,
    AgentRuntimeRegistry, AgentRuntimeTarget, AgentStatus, AgentStopReason,
    DurableAgentUpdateRecorder, FirstMessageDelivery, FirstMessageRecord, InMemorySandboxStore,
    ResolvedAgentSkill, RuntimeBinding, Sandbox, SandboxCredentialAuthority,
    SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxStatus,
    SandboxWorkState, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState, WorktreeStatus,
};
use layer2_core::{
    rfc3339_at, AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId,
    SandboxProfileId, ServiceId, SkillId, SubjectId, WorkspaceId, WorkspaceProfileId, WorktreeId,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::wire::WireOperation;
use layer3_adapter::{
    AdapterError, AgentSkill, AgentSlot, ConversationInput, ConversationInputSender,
    ConversationUpdate, RuntimeCredential, RuntimeHandle, SandboxAdapter, SandboxCapacity,
    SandboxSpec, WorkspaceSource as AdapterWorkspaceSource,
};
use tokio::sync::mpsc;

use super::agent_skills::{AgentSkillResolutionError, AgentSkillResolver, EmptyAgentSkillResolver};
use super::agent_worker::{AgentWorker, AgentWorkerConfig, AgentWorkerDependencies};
use super::live_agents::{
    CmaRegistryHost, LiveAgentAttachmentIdentity, LiveAgentConnectionLossHandler, LiveAgentRegistry,
    LiveAgentRegistryError, LiveAgentTarget,
};

pub(crate) mod context_overlap_fixture;
mod fixture_store;
use fixture_store::FixtureStore;
mod active_recovery_tests;
mod cleanup_contention_tests;
mod cleanup_scheduling_tests;
mod connection_contention_tests;
mod connection_failure_tests;
mod create_completion_tests;
pub(in crate::sandbox) mod first_message_contention_tests;
mod first_message_publication_tests;
mod ledger_hold_tests;
mod lifecycle_connection_tests;
mod lifecycle_failure_tests;
mod open_publication_recovery_tests;
mod ownership_pacing_tests;
mod prepared_pair_tests;
mod retired_runtime_tests;
mod runtime_attachment_tests;
mod sdk_conformance_tests;
mod settings_replay_tests;

mod lifecycle_mongo;

mod sign_in_tests;
mod skill_home;
mod skill_material_tests;
mod skill_publication_contention_tests;
mod staged_connection_tests;
mod startup_failure_tests;
mod startup_hold_tests;
mod startup_inspection_epoch_tests;
mod startup_publication_tests;
mod startup_scheduling_tests;
mod warm_handoff_tests;
mod work_retry_policy_tests;
mod workspace_removal_tests;
mod worktree_recovery_tests;

struct Harness<S = InMemorySandboxStore> {
    store: Arc<S>,
    worker: Arc<AgentWorker>,
    registry: Arc<LiveAgentRegistry>,
    backend: InMemoryHostedBackend,
    adapter: Arc<dyn SandboxAdapter>,
    runtime: RuntimeHandle,
    workspace: Workspace,
    now: SystemTime,
    updates: Arc<DurableAgentUpdateRecorder>,
}

impl Harness {
    async fn new(skills: Arc<dyn AgentSkillResolver>) -> Self {
        Self::with_generation(skills, 1).await
    }

    async fn with_upgrade_support(skills: Arc<dyn AgentSkillResolver>) -> Self {
        Self::with_store_services_home(
            Arc::new(InMemorySandboxStore::default()),
            skills,
            1,
            None,
            true,
        )
        .await
    }

    async fn with_scoped_startup(
        skills: Arc<dyn AgentSkillResolver>,
    ) -> (
        Self,
        Arc<layer2_core::agent_ownership::test_support::MemoryOwnershipStore>,
        Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
    ) {
        let mut harness = Self::with_upgrade_support(skills.clone()).await;
        let (ownership, coordinator) = lifecycle_failure_tests::owner().await;
        harness.registry.install_ownership(coordinator.clone());
        harness.now = SystemTime::now();
        let mut config = AgentWorkerConfig::new(coordinator.instance_id.clone(), DEPLOYMENT_ID)
            .with_ownership(Some(coordinator.clone()));
        config.lease_duration = Duration::from_secs(30);
        config.retry_delay = Duration::from_secs(1);
        config.open_timeout = Duration::from_secs(2);
        harness.worker = AgentWorker::new(
            AgentWorkerDependencies {
                store: harness.store.clone(),
                adapter: harness.adapter.clone(),
                skills,
                registry: harness.registry.clone(),
                updates: harness.updates.clone(),
                operations: AgentOperationService::new(
                    harness.store.clone(),
                    harness.registry.clone(),
                ),
            },
            config,
        );
        startup_scheduling_tests::install_memory_startup(&harness.worker, harness.store.clone());
        (harness, ownership, coordinator)
    }

    async fn with_generation(skills: Arc<dyn AgentSkillResolver>, generation: u64) -> Self {
        Self::with_store(
            Arc::new(InMemorySandboxStore::default()),
            skills,
            generation,
        )
        .await
    }
}

impl<S: FixtureStore> Harness<S> {
    async fn with_store(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
    ) -> Self {
        Self::with_store_services(store, skills, generation, None).await
    }

    async fn with_store_services(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
    ) -> Self {
        Self::with_store_services_home(store, skills, generation, services, false).await
    }
    async fn with_store_services_home(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
        persistent_home: bool,
    ) -> Self {
        Self::with_store_services_home_and_workspace(
            store,
            skills,
            generation,
            services,
            persistent_home,
            |_| WorkspaceId::generate(),
        )
        .await
    }

    /// A persistent-Home harness whose retained Home carries an exact
    /// native-pool claim, as a numbered retained Pause of the parent requires.
    pub(super) async fn with_store_native_pool_home(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
    ) -> Self {
        Self::with_store_home(
            store,
            skills,
            generation,
            None,
            true,
            |_| WorkspaceId::generate(),
            true,
        )
        .await
    }

    async fn with_store_services_home_and_workspace(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
        persistent_home: bool,
        workspace_id_for_sandbox: impl FnOnce(&SandboxId) -> WorkspaceId,
    ) -> Self {
        Self::with_store_home(
            store,
            skills,
            generation,
            services,
            persistent_home,
            workspace_id_for_sandbox,
            false,
        )
        .await
    }

    async fn with_store_home(
        store: Arc<S>,
        skills: Arc<dyn AgentSkillResolver>,
        generation: u64,
        services: Option<Vec<ServiceId>>,
        persistent_home: bool,
        workspace_id_for_sandbox: impl FnOnce(&SandboxId) -> WorkspaceId,
        native_pool_home: bool,
    ) -> Self {
        assert!(persistent_home || !native_pool_home);
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_788_537_600);
        let stamp = rfc3339_at(now);
        let owner = SubjectId::new("owner");
        let sandbox_id = SandboxId::generate();
        let workspace_id = workspace_id_for_sandbox(&sandbox_id);
        let mut sandbox = sandbox(&sandbox_id, owner.clone(), &stamp);
        if let Some(mut services) = services {
            services.sort();
            sandbox.credential.reaches = services.clone();
            sandbox.profile.content.service_scopes = services;
            sandbox.profile.digest =
                layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
        }
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = Arc::new(if native_pool_home {
            skill_home::attach_native_pool(adapter, &mut sandbox)
        } else {
            skill_home::attach(adapter, &mut sandbox)
        });
        // A pooled Home runs the pool's digest-pinned image, which its bound
        // runtime records; inspection renders that exact image again.
        let pooled_image = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.native_pool.as_ref())
            .map(|native| native.request.pool.spec.image.uri.clone());
        let mut spec = sandbox_spec(&sandbox);
        spec.runtime_image.clone_from(&pooled_image);
        let runtime = adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                generation, spec,
            ))
            .await
            .unwrap();
        let status = adapter.runtime_status(&runtime).await.unwrap();
        let rt_op_id =
            layer2_core::DeterministicKeyTree::new(sandbox_id.as_str(), "fixture-bootstrap", 1)
                .supervisor_operation_key("bootstrap_runtime");
        let receipt = adapter
            .bootstrap_runtime(
                &runtime,
                &BootstrapRuntimeRequest::new_v4(
                    1,
                    BootstrapRuntimePayload {
                        rt_op_id: rt_op_id.to_string(),
                        credential: CredentialPlan {
                            value: RuntimeCredential::new("opaque-sandbox-key"),
                            custody_generation: Some(3),
                            github_route: None,
                        },
                        install: CommandPlan {
                            commands: Vec::new(),
                            timeout_seconds: 10,
                            total_timeout_seconds: 10,
                            output_limit_bytes: 1024,
                        },
                        default_workspace: WorkspacePlan {
                            workspace_id: workspace_id.to_string(),
                            name: "project".into(),
                            source: AdapterWorkspaceSource::Init,
                            clone_depth: 1,
                            repository_connection_id: None,
                        },
                    },
                    MutationProvenance {
                        originating_fence: 1,
                        runtime: RuntimeIdentity {
                            sandbox_id: status.sandbox_id,
                            generation: status.generation,
                            home_identity: status.home_identity,
                            boot_id: status.boot_id.clone(),
                        },
                        workspace_id: None,
                    },
                ),
            )
            .await
            .unwrap()
            .receipt
            .default_workspace;
        if !persistent_home {
            sandbox.lifecycle.home = None;
        }
        sandbox.runtime = Some(RuntimeBinding {
            boot_id: persistent_home.then_some(status.boot_id),
            provision_generation: Some(generation),
            runtime_id: runtime.0.clone(),
            runtime_version: pooled_image
                .unwrap_or_else(|| CodexSandboxSpec::default().deployment.image.uri),
            bound_at: stamp.clone(),
        });
        sandbox.lifecycle.runtime_generation_high_water = generation;
        store.create_sandbox(sandbox).await.unwrap();

        let workspace = workspace(
            workspace_id,
            sandbox_id,
            owner,
            receipt.path,
            receipt.resolved_commit,
            &stamp,
        );
        store.create_workspace(workspace.clone()).await.unwrap();

        let registry = Arc::new(LiveAgentRegistry::default());
        let operations = AgentOperationService::new(store.clone(), registry.clone());
        let updates = DurableAgentUpdateRecorder::new(store.clone());
        let dependencies = AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills,
            registry: registry.clone(),
            updates: updates.clone(),
            operations,
        };
        let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
        config.lease_duration = Duration::from_secs(30);
        config.retry_delay = Duration::from_secs(1);
        config.open_timeout = Duration::from_secs(2);
        let worker = AgentWorker::new(dependencies, config);
        Self {
            store,
            worker,
            registry,
            backend,
            adapter,
            runtime,
            workspace,
            now,
            updates,
        }
    }

    async fn admit(&self, key: &str, skills: Vec<SkillRef>) -> Agent {
        self.admit_with_first_message(key, skills, None).await
    }

    async fn admit_with_first_message(
        &self,
        key: &str,
        skills: Vec<SkillRef>,
        first_message: Option<&str>,
    ) -> Agent {
        let stamp = rfc3339_at(self.now);
        let result = self
            .store
            .admit_agent(AgentAdmission {
                binding: None,
                created_by: None,
                owner: self.workspace.owner.clone(),
                workspace_id: self.workspace.id.clone(),
                agent_id: AgentId::generate(),
                worktree_id: WorktreeId::generate(),
                profile: agent_profile(skills),
                capabilities: RuntimeCapabilities::new([
                    RuntimeCapability::Conversation,
                    RuntimeCapability::Steer,
                    RuntimeCapability::Interrupt,
                    RuntimeCapability::Usage,
                    RuntimeCapability::Resources,
                ]),
                title: None,
                first_message: first_message
                    .map(|text| FirstMessageRecord::new(key, text, stamp.clone()).unwrap()),
                origin: AgentOrigin::Manual,
                creation_key: key.into(),
                event_at: stamp,
            })
            .await
            .unwrap();
        match result {
            AgentAdmissionResult::Created(creation) => creation.agent,
            AgentAdmissionResult::Existing(_) => panic!("expected fresh admission"),
        }
    }

    async fn run(&self, id: &AgentId, now: SystemTime) {
        let started = tokio::time::Instant::now();
        let mut at = now;
        for attempt in 1..=250 {
            if self.worker.run_one(id, at).await.unwrap() {
                return;
            }
            if attempt == 250 {
                let agent = self.stored(id).await;
                panic!(
                    "agent {id:?} did no work: status={:?} ready_at={:?} lease={:?} now={now:?} elapsed={:?} attempts={attempt}",
                    agent.status,
                    agent.work.ready_at,
                    agent.operation_lease(),
                    started.elapsed()
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            at = now + started.elapsed();
        }
    }

    async fn drive_ready(&self, id: &AgentId) -> Agent {
        self.run(id, self.now).await;
        let agent = self.stored(id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        assert!(agent.operation_lease().is_none());
        agent
    }

    async fn stored(&self, id: &AgentId) -> Agent {
        self.store.get_agent(id).await.unwrap().unwrap()
    }
}

impl Harness {
    fn target(agent: &Agent) -> LiveAgentTarget {
        LiveAgentTarget {
            agent_id: agent.id.clone(),
            conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            runtime_generation: agent.conversation.runtime_generation.unwrap(),
        }
    }

    fn replace_input(
        &self,
        agent: &Agent,
        authority_fence: u64,
        input: ConversationInputSender,
    ) -> mpsc::Sender<ConversationUpdate> {
        let (updates, receiver) = mpsc::channel(4);
        let attachment = self
            .registry
            .attach(
                agent.id.clone(),
                agent.conversation.conversation_id.clone().unwrap(),
                agent.conversation.runtime_generation.unwrap(),
                authority_fence,
                RuntimeCapabilities::new([RuntimeCapability::Conversation]),
                input,
                receiver,
                Arc::new(NoopRecorder),
            )
            .unwrap();
        self.registry.publish_and_activate(&attachment).unwrap();
        updates
    }
}

#[derive(Default)]
struct ConnectionLossProbe {
    seen: Mutex<Vec<LiveAgentAttachmentIdentity>>,
}

#[async_trait::async_trait]
impl LiveAgentConnectionLossHandler<CmaRegistryHost> for ConnectionLossProbe {
    async fn connection_lost(&self, attachment: LiveAgentAttachmentIdentity) {
        self.seen.lock().unwrap().push(attachment);
    }
}

struct NoopRecorder;

#[async_trait::async_trait]
impl layer2_core::sandbox::AgentUpdateRecorder for NoopRecorder {
    async fn record_update(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
        _assembly: &mut layer2_core::sandbox::AgentMessageAssembly,
        _update: &ConversationUpdate,
        _appended_at: String,
    ) -> Result<
        layer2_core::sandbox::AgentUpdateOutcome,
        layer2_core::sandbox::AgentConversationError,
    > {
        Ok(layer2_core::sandbox::AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        })
    }
}

fn channels() -> (
    ConversationInputSender,
    mpsc::Receiver<ConversationUpdate>,
    mpsc::Sender<ConversationUpdate>,
) {
    let input = ConversationInputSender::spawn(4, |_| async { Ok(()) });
    let (updates, receiver) = mpsc::channel(4);
    (input, receiver, updates)
}

mod cleanup_cases;
mod connection_recovery_cases;
mod first_message_cases;
mod fixture_models;
use fixture_models::ScriptedSkills;
mod registry_cases;
mod skill_resolution_cases;
mod startup_cases;
use fixture_models::{agent_profile, sandbox, sandbox_spec, workspace, DEPLOYMENT_ID};

#[tokio::test]
async fn scoped_memory_startup_attaches_the_published_conversation() {
    let (harness, ownership, coordinator) =
        Harness::with_scoped_startup(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit("scoped-memory-startup", Vec::new()).await;
    ownership.set_parent(admitted.id.clone(), admitted.sandbox_id.clone());
    let ready = harness.drive_ready(&admitted.id).await;
    let target = Harness::target(&ready);
    let recording = harness.registry.published_attachment(&target).unwrap();
    assert_eq!(
        recording.identity().runtime_generation,
        target.runtime_generation
    );
    assert!(recording.identity().authority_fence > 0);
    let owner = coordinator
        .acquire_target(&layer2_core::agent_ownership::AgentPlacementTarget {
            agent_id: ready.id,
            sandbox_id: ready.sandbox_id,
        })
        .await
        .unwrap()
        .unwrap();
    assert!(harness
        .registry
        .owned_target_is_recording(&target, &owner.token));
}
