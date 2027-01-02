//! Exercise the owning Sandbox operation and the original prepared Agent receipt.

pub(in crate::sandbox) mod transfer_fixture {
    use crate::sandbox::credential::tests::{
        sandbox as provisioning_sandbox, RoutedCredentialProvider,
    };
    use crate::sandbox::live_agents::LiveAgentRegistry;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
    use crate::sandbox::worker::native_create::{PreparedCreateLineage, PreparedCreateReceipt};
    use crate::sandbox::worker::{
        ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorker, SandboxWorkerConfig,
        SandboxWorkerDependencies,
    };
    use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
    use layer2_core::profiles::WorkspaceProfileRef;
    use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
    use layer2_core::AgentId;
    use layer3_adapter::wire::v4::{PrepareAgentResourcesRequest, PrepareAgentResourcesResponse};
    use layer3_adapter::{
        AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel,
        ConversationUpdate, ResourceReading, RuntimeAdoptionRequest, RuntimeHandle,
        RuntimeInspection, RuntimeLifecycle, RuntimeObservation, RuntimeStatus, SandboxAdapter,
        SandboxSpec,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::SystemTime;

    pub(in crate::sandbox) struct PreparedTransferFixture {
        pub(in crate::sandbox) database: mongodb::Database,
        pub(in crate::sandbox) store: Arc<MongoSandboxStore>,
        pub(in crate::sandbox) custody: Arc<MongoSandboxCredentialStore>,
        provider: RoutedCredentialProvider,
        pub(in crate::sandbox) operation: OperationContext,
        pub(in crate::sandbox) parent: Sandbox,
        pub(in crate::sandbox) lineage: PreparedCreateLineage,
        credential: SandboxCredentialAuthority,
        pub(in crate::sandbox) result: PrepareAgentResourcesResponse,
        pub(in crate::sandbox) agent_id: AgentId,
        pub(in crate::sandbox) at: String,
    }

    impl PreparedTransferFixture {
        pub(in crate::sandbox) async fn new() -> Self {
            Self::admitted(false).await
        }

        /// The Agent admits an automatic title, so an owner title uses the write-once Set path.
        pub(in crate::sandbox) async fn with_automatic_title() -> Self {
            Self::admitted(true).await
        }

        async fn admitted(automatic_title: bool) -> Self {
            use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
            use layer3_adapter::wire::v4::{
                PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
            };

            let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
            let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
            let name = format!("cma_c3d_transfer_{}", uuid::Uuid::new_v4().simple());
            let database = client.database(&name);
            let profiles = crate::store::MongoProfileStore::open(&client, &name)
                .await
                .unwrap();
            profiles
                .seed_default_profiles(
                    &crate::store::DefaultProfileSpec {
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
                    &layer2_core::profiles::PublicValueTestScanner([]),
                )
                .await
                .unwrap();
            let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
            store.install_sandbox_admission_routing_fixture().unwrap();
            let custody = Arc::new(store.create_credential_custody_fixture().await);
            let provider = RoutedCredentialProvider::new(custody.clone()).await;
            let admitted = if automatic_title {
                store
                    .claimed_automatic_title_create_fixture(provisioning_sandbox())
                    .await
            } else {
                store
                    .claimed_prepared_create_fixture(provisioning_sandbox())
                    .await
            };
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
                provider,
                operation,
                parent,
                lineage,
                credential: material.authority,
                result,
                agent_id,
                at,
            }
        }

        pub(in crate::sandbox) fn result(&self) -> PreparedCreateReceipt {
            PreparedCreateReceipt {
                parent: self.parent.clone(),
                lineage: self.lineage.clone(),
                credential: self.credential.clone(),
                resources: self.result.clone(),
            }
        }

        pub(in crate::sandbox) fn receiver(&self) -> Arc<PreparedReceiver> {
            let runtime = self.parent.runtime.as_ref().unwrap();
            let status = RuntimeStatus {
                agent_browser: false,
                agent_filesystem: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
                sandbox_id: self.parent.id.to_string(),
                generation: self.operation.runtime_generation,
                home_identity: self
                    .parent
                    .lifecycle
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap()
                    .identity()
                    .unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
                installation_ready: true,
                credential_ready: false,
                restore_pending: false,
                agent_processes: 1,
                owner_watermark: None,
            };
            Arc::new(PreparedReceiver {
                inspection: RuntimeInspection {
                    observation: RuntimeObservation {
                        sandbox_id: status.sandbox_id.clone(),
                        generation: status.generation,
                        handle: RuntimeHandle::new(&runtime.runtime_id),
                        image_sha256: String::new(),
                        spec_fingerprint: String::new(),
                        runtime_contract: "4".into(),
                        lifecycle: RuntimeLifecycle {
                            state: "running".into(),
                            reason: None,
                        },
                    },
                    status: Some(status),
                },
                response: self.result.clone(),
                inspections: AtomicUsize::new(0),
                refuses_inspection: AtomicBool::new(false),
                refuses_transfer: AtomicBool::new(false),
                loses_reply: AtomicBool::new(false),
                requests: Mutex::new(Vec::new()),
                settled: Mutex::new(None),
                pause: Mutex::new(None),
            })
        }

        pub(in crate::sandbox) async fn execute(
            &self,
            receiver: Arc<PreparedReceiver>,
        ) -> Result<PreparedCreateReceipt, PhaseBError> {
            self.execute_with_engine(receiver, false).await
        }

        pub(in crate::sandbox) async fn execute_with_engine(
            &self,
            receiver: Arc<PreparedReceiver>,
            engine_enabled: bool,
        ) -> Result<PreparedCreateReceipt, PhaseBError> {
            let registry = Arc::new(LiveAgentRegistry::default());
            let worker = SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: self.store.clone(),
                    adapter: receiver,
                    credentials: self.provider.controller.clone(),
                    workspaces: Arc::new(NoWorkspacePreparation),
                    registry: registry.clone(),
                },
                SandboxWorkerConfig::new(
                    self.operation.lease.owner_member.clone(),
                    "prepared-fixture",
                    self.parent
                        .runtime
                        .as_ref()
                        .unwrap()
                        .runtime_version
                        .clone(),
                    Default::default(),
                )
                .with_prepared_create_engine(engine_enabled),
            );
            worker
                .execute_prepared_create_in_fixture_scope(
                    &self.store,
                    &self.provider.controller,
                    &self.custody,
                    &self.operation,
                )
                .await
        }

        pub(in crate::sandbox) async fn publish(
            &self,
            receipt: PreparedCreateReceipt,
        ) -> Result<Confirmed<()>, layer2_core::sandbox::store::SandboxStoreError> {
            self.store
                .commit_prepared_create(&self.operation, &self.custody, receipt, &self.at)
                .await
        }

        pub(in crate::sandbox) async fn command(&self) -> mongodb::bson::Document {
            use mongodb::bson::{doc, Document};

            let commands = self.database.collection::<Document>("agent_commands");
            let filter = doc! {"agent_id": self.agent_id.as_str()};
            assert_eq!(commands.count_documents(filter.clone()).await.unwrap(), 1);
            commands.find_one(filter).await.unwrap().unwrap()
        }
    }

    pub(in crate::sandbox) struct PreparedReceiver {
        inspection: RuntimeInspection,
        response: PrepareAgentResourcesResponse,
        pub(in crate::sandbox) inspections: AtomicUsize,
        pub(in crate::sandbox) refuses_inspection: AtomicBool,
        pub(in crate::sandbox) refuses_transfer: AtomicBool,
        pub(in crate::sandbox) loses_reply: AtomicBool,
        pub(in crate::sandbox) requests: Mutex<Vec<PrepareAgentResourcesRequest>>,
        pub(in crate::sandbox) settled: Mutex<Option<PrepareAgentResourcesResponse>>,
        pause: Mutex<Option<PauseTransfer>>,
    }

    struct PauseTransfer {
        entered: tokio::sync::oneshot::Sender<()>,
        resume: tokio::sync::oneshot::Receiver<()>,
    }

    impl PreparedReceiver {
        pub(in crate::sandbox) fn pause_after_effect(
            &self,
        ) -> (
            tokio::sync::oneshot::Receiver<()>,
            tokio::sync::oneshot::Sender<()>,
        ) {
            let (settled, entered) = tokio::sync::oneshot::channel();
            let (resume, release) = tokio::sync::oneshot::channel();
            assert!(self
                .pause
                .lock()
                .unwrap()
                .replace(PauseTransfer {
                    entered: settled,
                    resume: release,
                })
                .is_none());
            (entered, resume)
        }
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for PreparedReceiver {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        async fn inspect_runtime(
            &self,
            request: &RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
            let observed = &self.inspection.observation;
            assert_eq!(request.handle, observed.handle);
            assert_eq!(request.generation, observed.generation);
            assert_eq!(request.spec.sandbox_id, observed.sandbox_id);
            self.inspections.fetch_add(1, Ordering::SeqCst);
            if self.refuses_inspection.load(Ordering::SeqCst) {
                return Err(AdapterError::Unavailable(
                    "retained process not observed".into(),
                ));
            }
            Ok(Some(self.inspection.clone()))
        }

        async fn prepare_agent_resources(
            &self,
            handle: &RuntimeHandle,
            request: &PrepareAgentResourcesRequest,
        ) -> layer3_adapter::Result<PrepareAgentResourcesResponse> {
            assert_eq!(handle, &self.inspection.observation.handle);
            let status = self.inspection.status.as_ref().unwrap();
            let provenance = request
                .provenance
                .as_ref()
                .expect("prepared transfer authority");
            assert_eq!(provenance.runtime.sandbox_id, status.sandbox_id);
            assert_eq!(provenance.runtime.generation, status.generation);
            assert_eq!(provenance.runtime.boot_id, status.boot_id);
            assert_eq!(provenance.runtime.home_identity, status.home_identity);
            assert_eq!(
                request.request.resources.agent_id,
                self.response.receipt.resources.agent_id
            );
            assert_eq!(
                request.request.conversation_id,
                self.response.receipt.conversation_id
            );
            {
                let mut requests = self.requests.lock().unwrap();
                if let Some(original) = requests.first() {
                    assert_eq!(request.request, original.request);
                    assert_eq!(request.provenance, original.provenance);
                }
                requests.push(request.clone());
            }
            if self.refuses_transfer.load(Ordering::SeqCst) {
                return Err(AdapterError::Unsupported(
                    "retained receiver refused transfer".into(),
                ));
            }
            let mut response = self.response.clone();
            response.authority_fence = request.authority_fence;
            self.settled
                .lock()
                .unwrap()
                .get_or_insert_with(|| response.clone());
            let pause = self.pause.lock().unwrap().take();
            if let Some(pause) = pause {
                pause.entered.send(()).unwrap();
                pause.resume.await.unwrap();
            }
            if self.loses_reply.swap(false, Ordering::SeqCst) {
                return Err(AdapterError::Unavailable(
                    "prepared transfer reply was lost".into(),
                ));
            }
            Ok(response)
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("prepared transfer never provisions a replacement runtime");
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            _retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("the guarded Sandbox transfer returns its retained attachment");
        }

        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("prepared transfer does not read capacity");
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("prepared transfer retains the admitted runtime");
        }
    }

    struct NoWorkspacePreparation;

    #[async_trait::async_trait]
    impl ProfileWorkspaceProvisioner for NoWorkspacePreparation {
        async fn create_profile_workspace(
            &self,
            _: &Sandbox,
            _: &RuntimeHandle,
            _: &WorkspaceProfileRef,
            _: u16,
            _: &str,
        ) -> Result<(), SandboxDependencyError> {
            panic!("prepared transfer retains the original Workspace");
        }
    }
}
