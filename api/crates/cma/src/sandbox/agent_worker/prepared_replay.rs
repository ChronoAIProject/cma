//! Exercise the owning Sandbox operation and the original prepared Agent receipt.

mod claim_tests {
    use super::*;
    use crate::store::agent_access_fixtures as fixtures;
    use layer2_core::sandbox::{AgentStatus, AgentStopReason, FirstMessageRecord};

    fn open_pair() -> (Agent, Agent) {
        let sandbox = fixtures::sandbox("prepared-claim");
        let workspace = fixtures::workspace(&sandbox, "prepared-claim");
        let mut completed = fixtures::admission(&workspace, "prepared-claim")
            .materialize(&workspace)
            .unwrap()
            .agent;
        completed
            .work
            .schedule(AgentWorkStep::OpenConversation, fixtures::NOW.into());
        let mut claimed = completed.clone();
        claimed
            .work
            .claim(
                "worker".into(),
                fixtures::NOW,
                "2026-09-05T00:01:00Z".into(),
            )
            .unwrap();
        claimed.revision += 1;
        (completed, claimed)
    }

    #[test]
    fn prepared_claim_accepts_only_the_next_claim_and_owner_startup_metadata() {
        let (completed, mut claimed) = open_pair();
        assert!(same_prepared_open(&completed, &claimed));
        claimed.title = Some("Owner title".into());
        claimed.conversation.first_message = Some(
            FirstMessageRecord::new(&claimed.creation_key, "Run once", fixtures::NOW).unwrap(),
        );
        claimed.conversation.last_seq += 1;
        claimed.revision += 1;
        assert!(same_prepared_open(&completed, &claimed));
        for variant in 0..9 {
            let mut changed = claimed.clone();
            match variant {
                0 => changed.work.lease = None,
                1 => {
                    changed.work.lease.as_mut().unwrap().fence += 1;
                    changed.work.next_fence += 1;
                }
                2 => changed.work.step = AgentWorkStep::FenceInteraction,
                3 => changed.requested_stop_reason = Some(AgentStopReason::Owner),
                4 => changed.status = AgentStatus::Stopped,
                5 => changed.profile.content.system_prompt = "Changed settings".into(),
                6 => changed.work.warm_conversation_id = Some("different-conversation".into()),
                7 => changed.sandbox_id = layer2_core::SandboxId::generate(),
                8 => changed.conversation.conversation_id = Some("already-open".into()),
                _ => unreachable!(),
            }
            assert!(
                !same_prepared_open(&completed, &changed),
                "variant {variant}"
            );
        }
    }
}

pub(in crate::sandbox) mod transfer_fixture {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use crate::sandbox::live_agents::LiveAgentRegistry;
    use crate::sandbox::worker::fenced_timeout::{Confirmed, PhaseBError};
    use crate::sandbox::worker::native_create::PreparedCreateReceipt;
    use crate::sandbox::worker::{
        ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorker, SandboxWorkerConfig,
        SandboxWorkerDependencies,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::profiles::WorkspaceProfileRef;
    use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder, Sandbox};
    use layer3_adapter::wire::v4::{PrepareAgentResourcesRequest, PrepareAgentResourcesResponse};
    use layer3_adapter::{
        AdapterCapabilities, AdapterError, ResourceReading, RuntimeAdoptionRequest, RuntimeHandle,
        RuntimeInspection, RuntimeLifecycle, RuntimeObservation, RuntimeStatus, SandboxAdapter,
        SandboxSpec,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::time::SystemTime;

    pub(in crate::sandbox) struct PreparedTransferFixture {
        pub(in crate::sandbox) database: mongodb::Database,
        pub(in crate::sandbox) store: Arc<MongoSandboxStore>,
        pub(in crate::sandbox) custody: Arc<crate::store::MongoSandboxCredentialStore>,
        provider: RoutedCredentialProvider,
        pub(in crate::sandbox) operation: crate::sandbox::worker::fenced_timeout::OperationContext,
        pub(in crate::sandbox) parent: layer2_core::sandbox::Sandbox,
        pub(in crate::sandbox) lineage:
            crate::sandbox::worker::native_create::PreparedCreateLineage,
        credential: layer2_core::sandbox::SandboxCredentialAuthority,
        pub(in crate::sandbox) result: layer3_adapter::wire::v4::PrepareAgentResourcesResponse,
        pub(in crate::sandbox) agent_id: layer2_core::AgentId,
        pub(in crate::sandbox) at: String,
    }

    impl PreparedTransferFixture {
        pub(in crate::sandbox) async fn new() -> Self {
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
                    &[],
                )
                .await
                .unwrap();
            let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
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

        pub(in crate::sandbox) fn result(
            &self,
        ) -> crate::sandbox::worker::native_create::PreparedCreateReceipt {
            crate::sandbox::worker::native_create::PreparedCreateReceipt {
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
            let registry = Arc::new(LiveAgentRegistry::default());
            let worker = SandboxWorker::new(
                SandboxWorkerDependencies {
                    store: self.store.clone(),
                    adapter: receiver,
                    credentials: self.provider.controller.clone(),
                    workspaces: Arc::new(NoWorkspacePreparation),
                    registry: registry.clone(),
                    updates: DurableAgentUpdateRecorder::new(self.store.clone()),
                    operations: AgentOperationService::new(self.store.clone(), registry),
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
                ),
            );
            worker
                .execute_prepared_create(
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
            _: &RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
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
