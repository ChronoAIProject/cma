use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;

#[derive(Default)]
pub(super) struct SetupSendGate {
    pub(super) enabled: std::sync::atomic::AtomicBool,
    pub(super) entered: tokio::sync::Notify,
    pub(super) release: tokio::sync::Notify,
}

pub(super) struct Fixture {
    pub(super) client: Client,
    pub(super) database: String,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) agent: Agent,
    pub(super) source: AdmittedAgentCommand,
    pub(super) worker: Arc<AgentCommandWorker>,
    pub(super) execution: Arc<crate::commands::ResourceCommandExecution>,
    pub(super) service: Arc<AgentCommandService>,
    pub(super) owner: CallerContext,
    pub(super) sends: Arc<std::sync::atomic::AtomicUsize>,
    pub(super) effects: Arc<Mutex<Vec<ConversationInput>>>,
    pub(super) setup_send_gate: Arc<SetupSendGate>,
}

impl Fixture {
    pub(super) async fn new(purpose: FirstMessagePurpose, desktop: bool, lose_ack: bool) -> Self {
        Self::with_preparation_age(purpose, desktop, lose_ack, Duration::ZERO).await
    }

    pub(super) async fn with_preparation_age(
        purpose: FirstMessagePurpose,
        desktop: bool,
        lose_ack: bool,
        preparation_age: Duration,
    ) -> Self {
        Self::with_runtime(purpose, desktop, lose_ack, preparation_age, false).await
    }

    pub(super) async fn for_setup_race(purpose: FirstMessagePurpose) -> Self {
        Self::with_runtime(purpose, false, false, Duration::ZERO, true).await
    }

    async fn with_runtime(
        purpose: FirstMessagePurpose,
        desktop: bool,
        lose_ack: bool,
        preparation_age: Duration,
        boot_identity: bool,
    ) -> Self {
        let mut sandbox = active_sandbox("sbx_onboarding");
        if boot_identity {
            bind_fixture_runtime(&mut sandbox);
        }
        Self::with_sandbox(purpose, desktop, lose_ack, preparation_age, sandbox, false).await
    }

    pub(super) async fn for_retained_setup() -> Self {
        Self::with_sandbox(
            FirstMessagePurpose::Setup,
            false,
            false,
            Duration::ZERO,
            MongoSandboxStore::retained_pause_fixture_sandbox(),
            true,
        )
        .await
    }

    async fn with_sandbox(
        purpose: FirstMessagePurpose,
        desktop: bool,
        lose_ack: bool,
        preparation_age: Duration,
        sandbox: Sandbox,
        enroll_access: bool,
    ) -> Self {
        let (client, database) = database("onboarding_first_message").await;
        crate::store::migrations::prepare_bindings_for_test(&client.database(&database)).await;
        let store = MongoSandboxStore::open(&client, &database).await.unwrap();
        let workspace = ready_workspace(&sandbox, "ws_onboarding", "project");
        store.create_sandbox(sandbox).await.unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        let mut request = agent_admission(&workspace, "", "onboarding");
        request.event_at = layer2_core::rfc3339_at(SystemTime::now() - preparation_age);
        request.created_by = Some(ResourceActor::Human {
            subject: workspace.owner.clone(),
        });
        request.origin = AgentOrigin::Lifecycle {
            operation_id: "onboarding-operation".into(),
        };
        request.creation_key = format!(
            "lifecycle:{}",
            layer2_core::profiles::content_digest(&request.origin).unwrap()
        );
        request.capabilities = RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
        ]);
        let mut first = FirstMessageRecord::new(
            request.creation_key.clone(),
            "Inspect the project.",
            request.event_at.clone(),
        )
        .unwrap();
        first.purpose = Some(purpose);
        first.desktop = desktop;
        request.first_message = Some(first);
        let mut retry = request.clone();
        retry.agent_id = AgentId::generate();
        retry.worktree_id = WorktreeId::generate();
        let (one, two) = tokio::join!(store.admit_agent(request.clone()), store.admit_agent(retry));
        let creation = one.unwrap().creation().clone();
        assert_eq!(two.unwrap().creation(), &creation);
        let binding = creation
            .agent
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .common_binding
            .as_ref()
            .unwrap();
        assert!(binding.is_onboarding());
        assert_eq!(
            binding.receipt().envelope.actor,
            request.created_by.unwrap()
        );

        Self::from_agent_with_access(client, database, creation.agent, lose_ack, enroll_access)
            .await
    }

    pub(super) async fn from_agent(
        client: Client,
        database: String,
        agent: Agent,
        lose_ack: bool,
    ) -> Self {
        Self::from_agent_with_access(client, database, agent, lose_ack, false).await
    }

    async fn from_agent_with_access(
        client: Client,
        database: String,
        agent: Agent,
        lose_ack: bool,
        enroll_access: bool,
    ) -> Self {
        let binding = agent
            .conversation
            .first_message
            .as_ref()
            .unwrap()
            .common_binding
            .as_ref()
            .unwrap();
        // Reopening with the default switch proves durable selection wins.
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let source = store
            .get_command(&binding.receipt().envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(source.receipt, *binding.receipt());
        assert_eq!(source.receipt.agent_order, 1);
        assert_eq!(
            store.agent_commands.count_documents(doc! {}).await.unwrap(),
            1
        );
        let effects = Arc::new(Mutex::new(Vec::new()));
        let received = effects.clone();
        let setup_send_gate = Arc::new(SetupSendGate::default());
        let gate = setup_send_gate.clone();
        let input = ConversationInputSender::spawn(4, move |input| {
            let lost = lose_ack && matches!(input, ConversationInput::RecoverablePrompt { .. });
            let pause = matches!(input, ConversationInput::RecoverablePrompt { .. })
                && gate.enabled.swap(false, Ordering::SeqCst);
            let gate = gate.clone();
            received.lock().unwrap().push(input);
            async move {
                if pause {
                    gate.entered.notify_one();
                    gate.release.notified().await;
                }
                if lost {
                    Err(layer3_adapter::AdapterError::Rejected(
                        "the native writer lost its receipt".into(),
                    ))
                } else {
                    Ok(())
                }
            }
        });
        let (execution, sends) =
            super::super::super::execution_tests::fixture_interruptible_command_execution(
                &store, &agent, input,
            );
        let worker =
            AgentCommandWorker::new(store.clone(), execution.clone(), "onboarding-worker".into())
                .unwrap();
        // The command already exists while startup work owns preparation.
        worker
            .run_one(&source.receipt.envelope.command_id)
            .await
            .unwrap();
        assert_eq!(
            store
                .get_command(&source.receipt.envelope.command_id)
                .await
                .unwrap(),
            Some(source.clone())
        );
        assert_eq!(sends.load(Ordering::SeqCst), 0);
        let pending = store
            .agent_commands
            .find_one(doc! {"_id": source.receipt.envelope.command_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pending.get_str("status").unwrap(), "pending_startup");
        let agent = publish_startup(&store, &agent, &source.receipt, enroll_access).await;

        let access = Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(Authority),
        ));
        let service = AgentCommandService::new(store.clone(), access, Arc::new(Authority));
        let owner = owner_context(agent.owner.clone());
        Self {
            client,
            database,
            store,
            agent,
            source,
            worker,
            execution,
            service,
            owner,
            sends,
            effects,
            setup_send_gate,
        }
    }

    pub(super) async fn start(&self, assembly: &mut AgentMessageAssembly) {
        let id = &self.source.receipt.envelope.command_id;
        self.worker.run_one(id).await.unwrap();
        self.worker.run_one(id).await.unwrap();
        assert_eq!(self.sends.load(Ordering::SeqCst), 1);
        self.update(
            assembly,
            ConversationUpdate::Said(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                ContentBlock::from("First reply"),
            ))),
        )
        .await;
    }

    pub(super) async fn update(
        &self,
        assembly: &mut AgentMessageAssembly,
        update: ConversationUpdate,
    ) {
        DurableAgentUpdateRecorder::new(self.store.clone())
            .record_update(
                &self.agent.id,
                1,
                assembly,
                &update,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        self.store
            .reconcile_command(&self.source.receipt.envelope.command_id)
            .await
            .unwrap();
    }

    pub(super) fn original_receipt(&self) -> CommandReceiptView {
        let receipt = &self.source.receipt;
        CommandReceiptView {
            command_id: receipt.envelope.command_id.clone(),
            agent_id: receipt.envelope.agent_id.clone(),
            response_id: receipt.response_id.clone(),
            admitted_at: receipt.admitted_at.clone(),
            agent_order: receipt.agent_order,
            event_cursor: receipt.event_cursor,
        }
    }

    pub(super) async fn observe(&self) -> ResponseControlObservation {
        self.service
            .observe_response_controls(
                &self.owner,
                Some("fixture"),
                &self.agent.id,
                self.source.receipt.response_id.as_ref().unwrap(),
            )
            .await
            .unwrap()
    }

    pub(super) async fn close(self) {
        self.client.database(&self.database).drop().await.unwrap();
    }
}

pub(super) fn bind_fixture_runtime(sandbox: &mut Sandbox) -> bool {
    use layer2_core::sandbox::SandboxHome;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let missing_home = sandbox.lifecycle.home.is_none();
    if missing_home {
        let mut home = SandboxHome::reserve(
            &sandbox.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 8,
                template_name: "fixture-home".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-volume".into(),
            storage_generation: "fixture-volume-generation".into(),
        })
        .unwrap();
        sandbox.lifecycle.home = Some(Box::new(home));
    }
    let runtime = sandbox.runtime.as_mut().unwrap();
    // Legacy bindings permit an absent boot ID. A startup proof requires one.
    let missing_boot = runtime.boot_id.is_none();
    if missing_boot {
        runtime.boot_id = Some("f".repeat(32));
    }
    sandbox.validate().unwrap();
    missing_home || missing_boot
}

#[test]
fn onboarding_fixture_binds_a_missing_boot_once_even_with_an_existing_home() {
    let mut sandbox = active_sandbox("sbx_onboarding");
    bind_fixture_runtime(&mut sandbox);
    let runtime = sandbox.runtime.as_mut().unwrap();
    runtime.boot_id = None;
    assert!(bind_fixture_runtime(&mut sandbox));
    assert!(sandbox.runtime.as_ref().unwrap().boot_id.is_some());
    sandbox.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    let bound = sandbox.clone();
    assert!(!bind_fixture_runtime(&mut sandbox));
    assert_eq!(sandbox, bound);
}

async fn publish_startup(
    store: &Arc<MongoSandboxStore>,
    agent: &Agent,
    receipt: &AdmissionReceipt,
    enroll_access: bool,
) -> Agent {
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, AgentWorkerStore,
        StartupWorkFilter,
    };
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, MutationProvenance, OpenAgentCompletePayload,
        RuntimeIdentity, WorktreeTarget,
    };

    let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    if bind_fixture_runtime(&mut sandbox) {
        let previous = sandbox.revision;
        sandbox.revision += 1;
        store.save_sandbox(previous, sandbox).await.unwrap();
    }

    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "onboarding-startup-fixture",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = SystemTime::now();
    let holds = Default::default();
    let page = store
        .due_in(
            &scope,
            now,
            None,
            16,
            AgentWorkDiscovery::new(&holds, StartupWorkFilter::All),
        )
        .await
        .unwrap();
    let candidate = page
        .candidates
        .iter()
        .find(|candidate| candidate.id == agent.id)
        .unwrap();
    let claim = store
        .claim_in(&scope, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claim.first_command.as_ref(), Some(receipt));
    let effect_key = claim
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let base_commit = claim.workspace.resolved_commit.clone().unwrap();
    let payload = OpenAgentCompletePayload {
        rt_op_id: effect_key.to_string(),
        resources: AgentResourcePlan {
            agent_id: layer3_adapter::AgentSlot(agent.id.to_string()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: base_commit.clone(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    let runtime = claim.sandbox.runtime.as_ref().unwrap();
    let provenance = MutationProvenance {
        originating_fence: claim.lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: claim.sandbox.id.to_string(),
            generation: runtime.provision_generation.unwrap(),
            home_identity: claim
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
        },
        workspace_id: Some(claim.workspace.id.to_string()),
    };
    let proof = AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: effect_key.to_string(),
        open_request_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "onboarding-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect_key}", claim.worktree.name),
        worktree_base_commit: base_commit,
    };
    let written = store
        .agents
        .update_one(
            doc! {
                "_id": agent.id.as_str(),
                "status": "starting",
                "op_lease.op_id": &claim.lease.op_id,
                "op_lease.op_fence": i64::try_from(claim.lease.op_fence).unwrap(),
            },
            doc! { "$set": {
                "startup_open_payload": crate::store::sandbox_mongo::record_bson(&payload).unwrap(),
                "startup_open_provenance": crate::store::sandbox_mongo::record_bson(&provenance).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    if enroll_access {
        super::retained_setup::enroll_startup_access(store, &claim, &proof, &provenance).await;
    }
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &layer2_core::rfc3339_at(now))
            .await
            .unwrap(),
        AgentStartupPublication::Committed,
    );
    let published = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(published.status, AgentStatus::Ready);
    assert_eq!(
        published.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    let released = store
        .get_command(&receipt.envelope.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(released.receipt, *receipt);
    assert_eq!(released.status, AgentResponseStatus::Queued);
    published
}
