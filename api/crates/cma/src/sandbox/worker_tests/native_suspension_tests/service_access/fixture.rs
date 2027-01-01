use super::super::super::*;
use super::super::NativeBackend;
use super::backend::{Receiver, ScopedNativeBackend};
use super::pool::{scope_issuer_router, MongoNativePool, ScopeOwnerTokens};
use crate::auth::keys::KeyIssuer;
use crate::sandbox::credential::ManagedSandboxCredentials;
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::{RetainedSandboxEffects, SandboxReceiver};
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use crate::sandbox::SandboxReconciler;
use crate::store::{
    DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore,
};
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::{ThinkingEffort, WorkspaceProfileStore};
use layer2_core::sandbox::store::{
    AgentStore, SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, WorktreeStore,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy};
use mongodb::bson::doc;

pub(super) const SCOPE_IMAGE: &str =
    "registry.example/runtime@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub(super) const CHANGED_DEFAULT_IMAGE: &str =
    "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn native_home_policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: HomeVolumeMode::NativeVctFullHomeV2,
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: String::new(),
        template_generation: String::new(),
    }
}

pub(super) struct ScopeFixture {
    mongo: MongoFixture,
    pub(super) store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    managed: Arc<ManagedSandboxCredentials>,
    pub(super) harness: Harness,
    homes: Arc<MongoNativePool>,
    pub(super) backend: NativeBackend,
    issuer_server: tokio::task::JoinHandle<()>,
}

impl Drop for ScopeFixture {
    fn drop(&mut self) {
        self.issuer_server.abort();
    }
}

impl ScopeFixture {
    pub(super) async fn new() -> Self {
        let mongo = MongoFixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        mongo
            .rows
            .delete_one(doc! { "_id": mongo.ctx.resource_id() })
            .await
            .unwrap();
        let store = Arc::new(mongo.store.clone());
        let profiles = MongoProfileStore::open(&mongo.client, &mongo.rows.namespace().db)
            .await
            .unwrap();
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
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
                &PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let app = scope_issuer_router();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let issuer_server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let managed = ManagedSandboxCredentials::new(
            Arc::new(KeyIssuer::new(reqwest::Client::new(), base_url, "test")),
            Arc::new(ScopeOwnerTokens),
            custody.clone(),
        );
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let homes = MongoNativePool::new(store.clone());
        let backend = NativeBackend::new(harness.backend.clone());
        backend
            .retirement_records
            .store
            .set(harness.store.clone())
            .ok()
            .unwrap();
        Self {
            mongo,
            store,
            custody,
            managed,
            harness,
            homes,
            backend,
            issuer_server,
        }
    }

    pub(super) fn adapter(&self, image: &str) -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = image.into();
        *self.backend.retirement_home.lock().unwrap() = Some(self.homes.clone());
        let backend = ScopedNativeBackend {
            inner: self.backend.clone(),
            pool: self.homes.clone(),
        };
        Arc::new(CodexAdapter::with_backend(backend, config).with_home_volumes(self.homes.clone()))
    }

    pub(super) async fn worker_for_active(
        &self,
        sandbox: &Sandbox,
        image: &str,
    ) -> Arc<SandboxWorker> {
        let adapter = self.adapter(image);
        crate::sandbox::runtime_attachment::adopt_bound_runtime(adapter.as_ref(), sandbox, "test")
            .await
            .unwrap();
        self.worker_with_adapter(adapter, image)
    }

    fn worker_with_adapter(
        &self,
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        image: &str,
    ) -> Arc<SandboxWorker> {
        let mut config =
            SandboxWorkerConfig::new("fixture-member", "test", image, self.harness.policy.clone())
                .with_home_policy(Some(native_home_policy()));
        config.retry_delay = Duration::from_millis(50);
        let worker = SandboxWorker::new(
            self.harness.worker_dependencies(
                self.store.clone(),
                adapter.clone(),
                self.managed.clone(),
            ),
            config,
        );
        let receiver = Arc::new(Receiver {
            store: self.store.clone(),
        });
        worker
            .install_scoped_operations(
                self.store.clone(),
                SandboxReceiver(receiver),
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: self.store.clone(),
                    managed_credentials: Some(self.managed.clone()),
                    credential_store: self.custody.clone(),
                    image_update: NativeImageUpdate::new(
                        self.store.clone(),
                        adapter,
                        Arc::new(NoopFundingAdapter),
                        self.managed.clone(),
                        self.custody.clone(),
                        "test".into(),
                    ),
                },
            )
            .unwrap();
        worker
            .install_managed_credential_maintenance(self.managed.clone(), self.custody.clone())
            .unwrap();
        worker
    }

    pub(super) async fn create(&self) -> Sandbox {
        let mut sandbox = self.harness.create().await;
        // Pause refuses a Ready Workspace whose pinned profile Agents are
        // missing. This fixture never creates profile Agents, so it pins an
        // empty bootstrap roster instead of the default Workspace profile.
        let profiles = MongoProfileStore::open(&self.mongo.client, &self.mongo.rows.namespace().db)
            .await
            .unwrap();
        let profile = WorkspaceProfileId::generate();
        let at = layer2_core::now_rfc3339();
        profiles
            .create_workspace_profile(WorkspaceProfile {
                internal: false,
                id: profile.clone(),
                owner: sandbox.owner.clone(),
                name: "Scope bootstrap".into(),
                description: "Bootstrap workspace for the service access fixture.".into(),
                visibility: ProfileVisibility::Private,
                forked_from: None,
                uses_count: 0,
                draft: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "workspace".into(),
                    },
                    name: "workspace".into(),
                    setup_commands: Vec::new(),
                    agent_profiles: Vec::new(),
                },
                draft_version: 1,
                created_at: at.clone(),
                updated_at: at.clone(),
                retired_at: None,
            })
            .await
            .unwrap();
        let revision = profiles
            .publish_workspace_profile(&profile, 1, at)
            .await
            .unwrap();
        sandbox.profile.content.workspace_profiles =
            vec![WorkspaceProfileRef::new(profile, revision.revision)];
        sandbox.profile.digest =
            layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
        let id = sandbox.id.clone();
        let name = sandbox.name.clone();
        self.store
            .admit_sandbox(
                SandboxAdmission::new(
                    sandbox,
                    SandboxAdmissionName::Allocate(name),
                    10,
                    layer2_core::now_rfc3339(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        self.stored(&id).await
    }

    pub(super) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    async fn step(&self, id: &SandboxId, image: &str) -> bool {
        let adapter = self.adapter(image);
        SandboxReconciler::new(
            self.store.clone(),
            adapter.clone(),
            Arc::new(self.harness.policy.clone()),
            "test".into(),
        )
        .initialize(SystemTime::now())
        .await
        .unwrap();
        let worker = self.worker_with_adapter(adapter, image);
        worker.run_one(id, SystemTime::now()).await.unwrap()
    }

    pub(super) async fn drive(
        &self,
        id: &SandboxId,
        status: SandboxStatus,
        image: &str,
    ) -> Sandbox {
        for _ in 0..40 {
            let current = self.stored(id).await;
            if current.status == status {
                return current;
            }
            assert_ne!(
                current.status,
                SandboxStatus::Failed,
                "{:?}",
                current.failure
            );
            if !self.step(id, image).await {
                let wait = self
                    .mongo
                    .rows
                    .find_one(doc! { "_id": id.as_str() })
                    .await
                    .unwrap()
                    .and_then(|row| row.get_i64("op_retry_at_ms").ok())
                    .map(|retry_at| {
                        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
                        Duration::from_millis(
                            u64::try_from(retry_at.saturating_sub(now_ms).max(0)).unwrap_or(0) + 25,
                        )
                        .min(Duration::from_secs(6))
                    })
                    .unwrap_or_else(|| Duration::from_millis(250));
                tokio::time::sleep(wait).await;
            }
        }
        let stored = self.stored(id).await;
        let row = self
            .mongo
            .rows
            .find_one(doc! { "_id": id.as_str() })
            .await
            .unwrap();
        panic!(
            "lifecycle did not reach {status:?}: status={:?}, work={:?}, failure={:?}, runtime={:?}, has_home={}, row={row:?}",
            stored.status,
            stored.work,
            stored.failure,
            stored.runtime,
            stored.lifecycle.home.is_some()
        );
    }

    pub(super) async fn pause(&self, active: &Sandbox) -> Sandbox {
        self.store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                active.id.clone(),
                active.owner.clone(),
                layer2_core::now_rfc3339(),
                None,
            ))
            .await
            .unwrap();
        self.drive(&active.id, SandboxStatus::Paused, SCOPE_IMAGE)
            .await
    }

    pub(super) async fn prepare_agent(
        &mut self,
        active: &Sandbox,
        now: SystemTime,
    ) -> layer2_core::sandbox::Agent {
        use crate::sandbox::runtime_mapping::runtime_options;
        use layer2_core::sandbox::{AgentEffect, AgentWorkReceipt, Worktree, WorktreeStatus};
        use layer3_adapter::{
            codex::{render_open_agent_plan, CodexConfig},
            wire::v4::{
                CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest,
                MutationProvenance, OpenAgentCompleteRequest, WorkspacePlan, WorktreeTarget,
            },
            AgentHomeRequest,
        };

        let adapter = self.adapter(SCOPE_IMAGE);
        crate::sandbox::runtime_attachment::adopt_bound_runtime(adapter.as_ref(), active, "test")
            .await
            .unwrap();
        self.harness.adapter = adapter.clone();
        let mut agent = lifecycle_queue_tests::ready_agent(active, now);
        agent.creation_key = "restore-agent-1".into();
        agent.work.next_fence = 3;
        let runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
        let status = adapter.runtime_status(&runtime).await.unwrap();
        let runtime_id = RuntimeIdentity {
            sandbox_id: status.sandbox_id,
            generation: status.generation,
            home_identity: status.home_identity,
            boot_id: status.boot_id,
        };
        let workspace_operation =
            layer2_core::DeterministicKeyTree::new(agent.workspace_id.as_str(), "fixture-scope", 1)
                .supervisor_operation_key("initialize_workspace");
        let workspace = adapter
            .initialize_workspace(
                &runtime,
                &InitializeWorkspaceRequest::new_v4(
                    1,
                    InitializeWorkspacePayload {
                        rt_op_id: workspace_operation.to_string(),
                        workspace: WorkspacePlan {
                            workspace_id: agent.workspace_id.to_string(),
                            name: "project-1".into(),
                            source: layer3_adapter::WorkspaceSource::Init,
                            clone_depth: 1,
                            repository_connection_id: None,
                        },
                        setup: CommandPlan {
                            commands: vec![],
                            timeout_seconds: 10,
                            total_timeout_seconds: 10,
                            output_limit_bytes: 1024,
                        },
                    },
                    MutationProvenance {
                        originating_fence: 1,
                        runtime: runtime_id.clone(),
                        workspace_id: None,
                    },
                ),
            )
            .await
            .unwrap()
            .receipt
            .workspace;
        let mut worktree = Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: active.id.clone(),
            owner: active.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: String::new(),
            base_commit: workspace.resolved_commit,
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        };
        let open_operation =
            layer2_core::DeterministicKeyTree::new(agent.id.as_str(), "fixture-scope", 2)
                .supervisor_operation_key("open_agent_complete");
        let home = AgentHomeRequest::new(
            open_operation.as_str(),
            runtime_options(&agent, active, &worktree),
            String::new(),
            vec![],
        );
        let payload = render_open_agent_plan(
            &home,
            WorktreeTarget {
                workspace: workspace.name,
                name: worktree.name.clone(),
            },
            worktree.base_commit.clone(),
            &CodexConfig::default(),
        )
        .unwrap();
        let request_sha256 = layer2_core::profiles::content_digest(&payload).unwrap();
        let opened = adapter
            .open_agent_complete(
                &runtime,
                &OpenAgentCompleteRequest::new_v4(
                    2,
                    payload,
                    MutationProvenance {
                        originating_fence: 2,
                        runtime: runtime_id,
                        workspace_id: Some(agent.workspace_id.to_string()),
                    },
                ),
            )
            .await
            .unwrap();
        worktree.branch = opened.receipt.resources.branch;
        agent.work.receipts.push(AgentWorkReceipt {
            effect: AgentEffect::OpenConversation,
            operation_id: open_operation.to_string(),
            request_sha256,
            completed_at: rfc3339_at(now),
        });
        agent.conversation.conversation_id = Some(opened.receipt.conversation_id.to_string());
        agent.conversation.runtime_generation =
            active.runtime.as_ref().unwrap().provision_generation;
        self.store.create_worktree(worktree).await.unwrap();
        self.store
            .insert_retained_history_fixture(&mut agent, &rfc3339_at(now))
            .await;
        self.store.get_agent(&agent.id).await.unwrap().unwrap()
    }

    pub(super) async fn finish(&self) {
        self.mongo
            .client
            .database(&self.mongo.rows.namespace().db)
            .drop()
            .await
            .unwrap();
    }
}
