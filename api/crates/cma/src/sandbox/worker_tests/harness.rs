use super::*;
use layer2_core::sandbox::store::{AgentConversationUpdateStore, SandboxLifecycleStore};
use layer2_core::sandbox::AgentOperationStore;

pub(crate) struct WorkspaceRecorder {
    pub(crate) actions: ActionLog,
}

#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for WorkspaceRecorder {
    async fn create_profile_workspace(
        &self,
        _sandbox: &Sandbox,
        _runtime: &RuntimeHandle,
        profile: &WorkspaceProfileRef,
        index: u16,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        self.actions
            .push(format!("workspace:{index}:{}", profile.id));
        Ok(())
    }
}

pub(crate) struct AgentStopRecorder {
    pub(crate) actions: ActionLog,
}

#[async_trait::async_trait]
impl LiveAgentStopper for AgentStopRecorder {
    async fn stop_live_agents(
        &self,
        _sandbox: &Sandbox,
        _runtime: Option<&RuntimeHandle>,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        self.actions.push("stop-agents");
        Ok(())
    }
}

pub(in crate::sandbox) struct Harness {
    pub(super) store: Arc<InMemorySandboxStore>,
    pub(super) service: Arc<SandboxService>,
    pub(in crate::sandbox) worker: Arc<SandboxWorker>,
    pub(super) credentials: Arc<MemoryCredentials>,
    pub(super) backend: InMemoryHostedBackend,
    pub(super) adapter: Arc<dyn SandboxAdapter>,
    pub(super) registry: Arc<LiveAgentRegistry>,
    pub(super) actions: ActionLog,
    pub(super) reference: SandboxProfileRef,
    pub(super) policy: SandboxPolicy,
}

impl Harness {
    pub(in crate::sandbox) async fn new(
        commands: Vec<String>,
        workspace_count: u16,
        retention: Duration,
    ) -> Self {
        Self::new_with_retry_delay(commands, workspace_count, retention, Duration::from_secs(5))
            .await
    }

    pub(super) async fn new_with_retry_delay(
        commands: Vec<String>,
        workspace_count: u16,
        retention: Duration,
        retry_delay: Duration,
    ) -> Self {
        let profiles = Arc::new(InMemoryProfileStore::default());
        let mut workspace_profiles = Vec::new();
        for index in 0..workspace_count {
            workspace_profiles.push(seed_workspace_profile(&profiles, index).await);
        }
        let reference = seed_sandbox_profile(&profiles, commands, workspace_profiles).await;
        let store = Arc::new(InMemorySandboxStore::default());
        let policy = SandboxPolicy {
            max_sandboxes_per_owner: 10,
            max_sandboxes_per_visitor: 1,
            inactivity_pause_after_seconds: 15 * 60,
            checkpoint_interval_seconds: layer2_core::DEFAULT_CHECKPOINT_INTERVAL_SECONDS,
            retention_grace: retention,
            baseline_services: vec![ServiceId::new("baseline-model")],
        };
        let service = SandboxService::new(
            store.clone(),
            profiles,
            policy.clone(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        );
        let actions = ActionLog::default();
        let credentials = MemoryCredentials::new(actions.clone());
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter: Arc<dyn SandboxAdapter> = Arc::new(adapter);
        let registry = Arc::new(LiveAgentRegistry::default());
        let dependencies = SandboxWorkerDependencies {
            store: store.clone(),
            adapter: Arc::clone(&adapter),
            credentials: credentials.clone(),
            workspaces: Arc::new(WorkspaceRecorder {
                actions: actions.clone(),
            }),
            agents: Arc::new(AgentStopRecorder {
                actions: actions.clone(),
            }),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
        };
        let mut config =
            SandboxWorkerConfig::new("worker-a", "test", runtime_image(), policy.clone());
        config.lease_duration = Duration::from_secs(60);
        config.retry_delay = retry_delay;
        let worker = SandboxWorker::new(dependencies, config);
        Self {
            store,
            service,
            worker,
            credentials,
            backend,
            adapter,
            registry,
            actions,
            reference,
            policy,
        }
    }

    pub(super) async fn create(&self) -> Sandbox {
        self.service
            .create(
                &caller(
                    "owner",
                    [
                        Capability::CreateSandbox,
                        Capability::UseOwnSandboxes,
                        Capability::DeleteOwnSandbox,
                    ],
                ),
                CreateSandbox {
                    profile: self.reference.clone(),
                    name: None,
                    confirmed_digest: None,
                    origin: SandboxOrigin::Manual,
                },
            )
            .await
            .unwrap()
    }

    pub(super) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(super) async fn run(&self, id: &SandboxId, now: SystemTime) {
        assert!(self.worker.run_one(id, now).await.unwrap());
    }

    pub(super) async fn drive_active(&self, id: &SandboxId, now: SystemTime) -> Sandbox {
        loop {
            let sandbox = self.stored(id).await;
            if sandbox.status == SandboxStatus::Active {
                return sandbox;
            }
            self.run(id, now).await;
        }
    }

    pub(super) fn worker_with(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
    ) -> Arc<SandboxWorker> {
        self.worker_with_policy_source(
            holder,
            credentials,
            lease_duration,
            Arc::new(self.policy.clone()),
        )
    }

    pub(super) fn worker_with_policy_source(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
        policy: Arc<dyn SandboxPolicySource>,
    ) -> Arc<SandboxWorker> {
        self.worker_with_execution(
            holder,
            credentials,
            lease_duration,
            policy,
            Default::default(),
        )
    }

    pub(super) fn worker_with_execution(
        &self,
        holder: &str,
        credentials: Arc<dyn SandboxCredentialController>,
        lease_duration: Duration,
        policy: Arc<dyn SandboxPolicySource>,
        execution: layer2_core::sandbox::ProvisioningExecution,
    ) -> Arc<SandboxWorker> {
        let dependencies =
            self.worker_dependencies(self.store.clone(), self.adapter.clone(), credentials);
        let mut config =
            SandboxWorkerConfig::with_policy_source(holder, "test", runtime_image(), policy)
                .with_execution(execution);
        config.lease_duration = lease_duration;
        config.retry_delay = Duration::from_secs(5);
        SandboxWorker::new(dependencies, config)
    }

    pub(super) fn worker_with_adapter(
        &self,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> Arc<SandboxWorker> {
        self.worker_with_runtime_image(holder, adapter, &runtime_image())
    }

    pub(super) fn worker_with_runtime_image(
        &self,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
        image: &str,
    ) -> Arc<SandboxWorker> {
        let dependencies =
            self.worker_dependencies(self.store.clone(), adapter, self.credentials.clone());
        let mut config = SandboxWorkerConfig::new(holder, "test", image, self.policy.clone());
        config.lease_duration = Duration::from_secs(60);
        config.retry_delay = Duration::from_secs(5);
        SandboxWorker::new(dependencies, config)
    }

    /// Use the selected store for worker transitions, output, and commands.
    pub(super) fn worker_dependencies<S>(
        &self,
        store: Arc<S>,
        adapter: Arc<dyn SandboxAdapter>,
        credentials: Arc<dyn SandboxCredentialController>,
    ) -> SandboxWorkerDependencies
    where
        S: SandboxLifecycleStore + AgentConversationUpdateStore + AgentOperationStore + 'static,
    {
        SandboxWorkerDependencies {
            store: store.clone(),
            adapter,
            credentials,
            workspaces: Arc::new(WorkspaceRecorder {
                actions: self.actions.clone(),
            }),
            agents: Arc::new(AgentStopRecorder {
                actions: self.actions.clone(),
            }),
            registry: self.registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store, self.registry.clone()),
        }
    }
}

pub(in crate::sandbox) mod fenced_mongo {
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
        ProviderObjectVersion, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        QuiescenceTarget,
    };
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::{sandbox_shard_id, SandboxId};
    use mongodb::bson::{self, doc, Document};
    use mongodb::{options::ClientOptions, Client, Collection};

    pub(in crate::sandbox) struct Fixture {
        pub(in crate::sandbox) client: Client,
        pub(in crate::sandbox) store: MongoSandboxStore,
        pub(in crate::sandbox) rows: Collection<Document>,
        pub(in crate::sandbox) ctx: OperationContext,
        pub(in crate::sandbox) now_ms: i64,
    }

    pub(in crate::sandbox) enum LeaseTiming {
        ActiveBudget,
        ElapsedBudget,
        ExpiredLease,
    }

    impl Fixture {
        pub(in crate::sandbox) async fn open(uri: &str, timing: LeaseTiming) -> Self {
            let uri = std::env::var(uri).expect("disposable replica set is required");
            let name = format!("cma_b1_{}", uuid::Uuid::new_v4().simple());
            let mut options = ClientOptions::parse(&uri).await.unwrap();
            options.app_name = Some(name.clone());
            let client = Client::with_options(options).unwrap();
            let store = MongoSandboxStore::open(&client, &name).await.unwrap();
            let now_ms = store
                .sandbox_phases("reviving")
                .server_time_ms()
                .await
                .unwrap();
            let admitted_ms = match timing {
                LeaseTiming::ActiveBudget => now_ms,
                LeaseTiming::ElapsedBudget | LeaseTiming::ExpiredLease => now_ms - 91_000,
            };
            let mut lease = ActiveOpLease::successor(
                None,
                "revive-fixture".into(),
                MajorOpKind::ReviveSandbox,
                "fixture-owner-a".into(),
                admitted_ms,
            )
            .unwrap();
            if matches!(timing, LeaseTiming::ElapsedBudget) {
                lease = lease.reacquire_expired(now_ms).unwrap();
            }
            let ctx = OperationContext {
                sandbox_id: SandboxId("sbx-expired-revive".into()),
                resource: OperationResource::Sandbox,
                lease,
                owner_epoch: 1,
                runtime_generation: 5,
                attempt: 0,
                quiescence_target: QuiescenceTarget::Allocation {
                    allocation_id: "fixture-allocation".into(),
                    claim: Some(ProviderObjectVersion {
                        uid: "fixture-claim".into(),
                        resource_version: "10".into(),
                    }),
                    controller: Some(ProviderObjectVersion {
                        uid: "fixture-controller".into(),
                        resource_version: "11".into(),
                    }),
                },
            };
            let rows = client.database(&name).collection("sandboxes");
            rows.insert_one(doc! {
                "_id": ctx.sandbox_id.as_str(),
                "status": "reviving",
                "owner_epoch": 1_i64,
                "runtime_generation": 5_i64,
                "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
                "op_attempt": i64::from(ctx.attempt),
                "shard_id": i32::from(sandbox_shard_id(ctx.resource_id())),
                "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
            })
            .await
            .unwrap();
            Self {
                client,
                store,
                rows,
                ctx,
                now_ms,
            }
        }

        pub(in crate::sandbox) async fn read_lease(&self) -> ActiveOpLease {
            let row = self
                .rows
                .find_one(doc! { "_id": self.ctx.sandbox_id.as_str() })
                .await
                .unwrap()
                .unwrap();
            bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap()
        }

        pub(in crate::sandbox) async fn take_over(
            &self,
            member: &str,
            epoch: u64,
        ) -> OperationContext {
            let incumbent = self
                .store
                .read_admitted_sandbox_operation(
                    &self.ctx.sandbox_id,
                    sandbox_shard_id(self.ctx.resource_id()),
                )
                .await
                .unwrap()
                .unwrap();
            assert_eq!(incumbent, self.ctx);
            let successor = self
                .store
                .sandbox_phases("reviving")
                .claim_expired_operation(&incumbent, member, epoch)
                .await
                .unwrap();
            let Confirmed::Applied(successor) = successor else {
                panic!("expired lease was not transferred: {successor:?}");
            };
            assert_eq!(self.read_lease().await, successor.lease);
            successor
        }

        pub(in crate::sandbox) async fn worker(&self) -> std::sync::Arc<super::SandboxWorker> {
            use super::{Arc, Duration, Harness, SandboxWorker, SandboxWorkerConfig};

            let fixture = Harness::new(Vec::new(), 0, Duration::ZERO).await;
            let config = SandboxWorkerConfig::new(
                &self.ctx.lease.owner_member,
                "fixture",
                super::runtime_image(),
                fixture.policy.clone(),
            );
            let dependencies = fixture.worker_dependencies(
                Arc::new(self.store.clone()),
                Arc::clone(&fixture.adapter),
                fixture.credentials.clone(),
            );
            SandboxWorker::new(dependencies, config)
        }

        pub(in crate::sandbox) async fn drop_database(self) {
            self.client
                .database(&self.rows.namespace().db)
                .drop()
                .await
                .unwrap();
        }
    }

    pub(in crate::sandbox) fn allocation_proof(
        ctx: &OperationContext,
        surviving_pods: usize,
    ) -> Option<QuiescenceProof> {
        QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().as_str().into(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                target: ctx.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods,
            },
        )
    }

    pub(in crate::sandbox) async fn assert_late_allocation_refused(fixture: &Fixture) {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::oneshot;

        let fenced = AtomicBool::new(false);
        let (release, wait) = oneshot::channel();
        let (refused, reply) = oneshot::channel();
        let old_request = async {
            wait.await.unwrap();
            refused.send(fenced.load(Ordering::SeqCst)).unwrap();
        };
        let phases = fixture.store.sandbox_phases("reviving");
        let now = || fixture.now_ms;
        let guard = FencedTimeoutGuard::new(&phases, &now);
        let mut rollback = fixture.ctx.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
        let drive = guard.run(
            &fixture.ctx,
            async { panic!("expired admission must not execute again") },
            async |ctx| {
                assert_eq!(
                    fixture.read_lease().await.phase,
                    OpExecPhase::FencingRollback
                );
                fenced.store(true, Ordering::SeqCst);
                release.send(()).unwrap();
                assert!(reply.await.unwrap());
                Ok(allocation_proof(ctx, 0))
            },
            async |()| panic!("expired allocation cannot publish success"),
            async |proof, cause| {
                phases
                    .commit_rollback_phase(
                        &rollback,
                        proof,
                        cause,
                        doc! { "$set": { "status": "paused" } },
                    )
                    .await
            },
        );
        let (result, ()) = tokio::join!(drive, old_request);
        assert_eq!(result.unwrap(), Outcome::RolledBack);
        let row = fixture
            .rows
            .find_one(doc! { "_id": fixture.ctx.resource_id() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "paused");
    }
}
