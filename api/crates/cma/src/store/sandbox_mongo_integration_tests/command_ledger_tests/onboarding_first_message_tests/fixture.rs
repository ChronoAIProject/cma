use super::*;

pub(super) async fn publish_parent_ready(store: &MongoSandboxStore, agent: &Agent) {
    let mut sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let now = layer2_core::now_rfc3339();
    let previous = sandbox.revision;
    assert_eq!(sandbox.status, SandboxStatus::Provisioning);
    // Feed the already reserved first turn the durable activation outcome.
    sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        boot_id: None,
        runtime_id: "fixture-runtime".into(),
        runtime_version: sandbox
            .profile
            .content
            .runtime_image
            .clone()
            .unwrap_or_else(|| "fixture-image".into()),
        provision_generation: Some(1),
        bound_at: now.clone(),
    });
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.status = SandboxStatus::Active;
    sandbox.updated_at.clone_from(&now);
    sandbox.revision += 1;
    store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: previous,
            sandbox: Box::new(sandbox),
            event_at: now.clone(),
            event: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            },
        })
        .await
        .unwrap();
    let mut workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let previous = workspace.revision;
    workspace.record_resolved_commit("a".repeat(40)).unwrap();
    workspace
        .transition(WorkspaceStatus::Ready, now, None)
        .unwrap();
    store.save_workspace(previous, workspace).await.unwrap();
}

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
        let (client, database) = database("onboarding_first_message").await;
        crate::store::migrations::prepare_bindings_for_test(&client.database(&database)).await;
        let store = MongoSandboxStore::open(&client, &database).await.unwrap();
        let mut sandbox = active_sandbox("sbx_onboarding");
        if boot_identity {
            use layer2_core::sandbox::SandboxHome;
            use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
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
            sandbox.runtime.as_mut().unwrap().boot_id = Some("f".repeat(32));
            sandbox.validate().unwrap();
        }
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

        Self::from_agent(client, database, creation.agent, lose_ack).await
    }

    pub(super) async fn from_agent(
        client: Client,
        database: String,
        mut agent: Agent,
        lose_ack: bool,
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
        let now = layer2_core::now_rfc3339();
        let mut worktree = store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        worktree.status = WorktreeStatus::Ready;
        worktree.revision += 1;
        store
            .worktrees
            .replace_one(
                doc! { "_id": worktree.id.as_str() },
                crate::store::worktrees::worktree_document(&worktree).unwrap(),
            )
            .await
            .unwrap();
        agent.status = AgentStatus::Ready;
        agent.ready_at = Some(now.clone());
        agent.conversation.conversation_id = Some("onboarding-conversation".into());
        agent.conversation.runtime_generation = Some(1);
        agent.work = AgentWorkState::new(AgentWorkStep::DispatchFirstMessage, now.clone());
        let expiry = layer2_core::rfc3339_at(
            std::time::SystemTime::now() + std::time::Duration::from_secs(60),
        );
        agent.work.claim("startup".into(), &now, expiry).unwrap();
        agent.revision += 1;
        agent.updated_at = now.clone();
        store
            .agents
            .update_one(
                doc! { "_id": agent.id.as_str() },
                doc! { "$set": crate::store::agents::agent_replacement_fields(&agent).unwrap() },
            )
            .await
            .unwrap();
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
        let operations: &AgentOperationService = &execution.operations;
        assert!(matches!(
            operations
                .dispatch_queued_first_message(
                    &agent.id,
                    AgentWorkAuthority::new("startup".into(), 1).unwrap(),
                )
                .await
                .unwrap(),
            FirstMessageDispatchOutcome::CommonCommand(_)
        ));
        assert_eq!(sends.load(Ordering::SeqCst), 0);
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
        agent.work = AgentWorkState::new(AgentWorkStep::None, now);
        agent.revision += 1;
        store
            .agents
            .update_one(
                doc! { "_id": agent.id.as_str() },
                doc! { "$set": crate::store::agents::agent_replacement_fields(&agent).unwrap() },
            )
            .await
            .unwrap();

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

pub(super) fn owner_context(subject: SubjectId) -> CallerContext {
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: subject.clone(),
            credential_id: "fixture".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    }
}
