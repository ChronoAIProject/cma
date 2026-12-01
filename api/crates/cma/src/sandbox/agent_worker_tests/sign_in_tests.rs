use super::*;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::AgentCleanupDebt;
use layer3_adapter::ConversationChannel;

pub(super) async fn opening_agent(harness: &Harness, name: &str) -> Agent {
    let admitted = harness.admit(name, vec![]).await;
    let shard = layer2_core::sandbox_shard_id(admitted.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "agent-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: admitted.id.clone(),
        sandbox_id: admitted.sandbox_id,
        shard_id: shard,
        placement_revision: scope.placement_revision,
    };
    let claim = harness
        .store
        .claim_in(&scope, &candidate, harness.now, None)
        .await
        .map_err(|err| err.store_error)
        .unwrap()
        .expect("the admitted StartAgent is due");
    assert_eq!(claim.agent.status, AgentStatus::Starting);
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.lease.phase, OpExecPhase::Executing);
    let mut agent = claim.agent;
    let key = claim
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    agent.hydrate_operation_lease(Some(claim.lease));
    agent
        .work
        .cleanup_debt
        .push(AgentCleanupDebt::open(key.to_string(), "a".repeat(64)));
    let expected = agent.revision;
    agent.revision += 1;
    harness
        .store
        .save_agent(expected, agent.clone())
        .await
        .unwrap();
    let mut sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let expected = sandbox.revision;
    sandbox.profile.content.model_access = ModelAccess::OwnCredentials;
    sandbox.credential.sign_in = SandboxSignInState::Complete;
    sandbox.revision += 1;
    harness.store.save_sandbox(expected, sandbox).await.unwrap();
    agent
}

#[tokio::test]
async fn startup_sign_in_reaches_durable_reads_before_authentication_completes() {
    startup_sign_in_visible(false).await;
}

#[tokio::test]
async fn retained_sign_in_reaches_durable_reads_before_authentication_completes() {
    startup_sign_in_visible(true).await;
}

async fn startup_sign_in_visible(retained: bool) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut agent = opening_agent(&harness, "sign-in-durable").await;
    let initial = agent.clone();
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (sender, receiver) = mpsc::channel(4);
    let authentication = async {
        let notice = ConversationUpdate::SignInRequired {
            url: "https://login.example.test/device".into(),
            code: Some("fixture-code".into()),
            message: None,
        };
        let notice = if retained {
            ConversationUpdate::RetainedEffect(layer3_adapter::RuntimeOutputUpdate::new(
                notice, true,
            ))
        } else {
            notice
        };
        sender.send(notice).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let logs = harness
                    .store
                    .agent_log(&initial.id, initial.conversation.last_seq, 10)
                    .await
                    .unwrap();
                if logs
                    .iter()
                    .any(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the user sees the challenge before authorizing the provider");
        let sandbox = harness
            .store
            .get_sandbox(&initial.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sandbox.credential.sign_in, SandboxSignInState::Required);
        sender
            .send(ConversationUpdate::Lost { frames: 2 })
            .await
            .unwrap();
        Ok(ConversationChannel {
            input: ConversationInputSender::spawn(4, |_| async { Ok(()) }),
            conversation_id: Some("authenticated-conversation".into()),
        })
    };
    let (channel, mut remaining) = harness
        .worker
        .await_startup_open(
            &mut agent,
            &parent,
            receiver,
            authentication,
            Duration::from_secs(2),
            harness.now,
        )
        .await
        .unwrap();
    assert_eq!(
        channel.conversation_id.as_deref(),
        Some("authenticated-conversation")
    );
    assert_eq!(agent.revision, initial.revision + 1);
    assert_eq!(agent.work, initial.work);
    assert_eq!(
        agent.conversation.last_seq,
        initial.conversation.last_seq + 1
    );
    assert!(matches!(
        remaining.recv().await,
        Some(ConversationUpdate::Lost { frames: 2 })
    ));
    assert!(agent.conversation.conversation_id.is_none());
}

#[tokio::test]
async fn startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    startup_timeout(false).await;
}

#[tokio::test]
async fn retained_startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    startup_timeout(true).await;
}

async fn startup_timeout(retained: bool) {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut agent = opening_agent(&harness, "sign-in-timeout").await;
    let initial = agent.clone();
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let (sender, receiver) = mpsc::channel(4);
    let opening = async {
        let notice = ConversationUpdate::SignInRequired {
            url: "https://login.example.test/device".into(),
            code: None,
            message: None,
        };
        let notice = if retained {
            ConversationUpdate::RetainedEffect(layer3_adapter::RuntimeOutputUpdate::new(
                notice, true,
            ))
        } else {
            notice
        };
        sender.send(notice).await.unwrap();
        std::future::pending::<layer3_adapter::Result<ConversationChannel>>().await
    };
    let error = harness
        .worker
        .await_startup_open(
            &mut agent,
            &parent,
            receiver,
            opening,
            Duration::from_millis(25),
            harness.now,
        )
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("agent_conversation_open_timeout"));
    let stored = harness.stored(&initial.id).await;
    assert_eq!(stored.work, initial.work);
    assert_eq!(
        stored.conversation.last_seq,
        initial.conversation.last_seq + 1
    );
    assert!(stored.conversation.conversation_id.is_none());
}

pub(super) async fn exercise_retained_output_replay() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use super::settings_replay_tests::install_mongo_worker;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer3_adapter::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };
    use layer3_adapter::{RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let mut fixture = Fixture::new(client.clone()).await;
    let admitted = fixture.harness.admit("admitted-replay", Vec::new()).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = fixture.harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = Harness::target(&ready);
    let authority = fixture.authority(&ready).await;
    let witnessed = fixture
        .harness
        .store
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .unwrap();
    let stream = witnessed.attachment.stream_id.map_or_else(
        || "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
        |id| id.to_string(),
    );
    assert_eq!(witnessed.attachment.conversation_id, target.conversation_id);
    fixture.harness.registry.detach_owner(&authority.token);
    assert!(fixture.harness.registry.resolve(&target).is_none());

    let adapter = Arc::new(ObserveRetainedOutput {
        inner: fixture.harness.adapter.clone(),
        updates: std::sync::OnceLock::new(),
    });
    fixture.harness.adapter = adapter.clone();
    install_mongo_worker(&mut fixture, client).await;
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.harness.registry.resolve(&target).is_some());

    let root = IngressBudget::new(2 * 1024 * 1024);
    let plan = |n| AllocationPlan::new("retained replay", &[n]).unwrap();
    let policy = IngressOwnershipPolicy::new(
        root,
        ClassBounds::new(2 * 1024 * 1024, plan(16 * 1024), plan(16 * 1024)).unwrap(),
    )
    .unwrap();
    let count = 260_u64;
    let updates = adapter.updates.get().expect("retained output channel");
    let (ack, mut acknowledgements) = mpsc::channel(32);
    let send = async {
        for cursor in 1..=count {
            let receipt = RuntimeOutputReceipt::new(
                RuntimeOutputSource {
                    stream_id: stream.clone(),
                    cursor,
                    native_conversation_id: target.conversation_id.clone(),
                    payload_sha256: format!("{cursor:064x}"),
                },
                ack.clone(),
            );
            let admitted = policy
                .reserve(IngressClass::Data, plan(1024))
                .unwrap()
                .initialize(|| ConversationUpdate::RuntimeOutput {
                    receipt,
                    update: None,
                });
            updates
                .send(ConversationUpdate::RetainedEffect(
                    RuntimeOutputUpdate::from_admitted(admitted),
                ))
                .await
                .unwrap();
        }
    };
    let receive = async {
        for expected in 1..=count {
            let receipt = acknowledgements
                .recv()
                .await
                .expect("durable acknowledgement");
            assert_eq!(receipt.stream_id, stream);
            assert_eq!(receipt.cursor, expected);
            assert_eq!(receipt.native_conversation_id, target.conversation_id);
        }
    };
    tokio::time::timeout(Duration::from_secs(20), async {
        tokio::join!(send, receive);
    })
    .await
    .expect("the retained recorder must drain every admitted receipt");
    let checkpoint = layer2_core::sandbox::store::AgentConversationStore::agent_message_checkpoint(
        fixture.harness.store.as_ref(),
        &ready.id,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(checkpoint.runtime_generation, target.runtime_generation);
    let output = checkpoint.output.unwrap();
    assert_eq!(output.cursor, count);
    assert_eq!(output.stream_id, stream);
    assert_eq!(output.native_conversation_id, target.conversation_id);
    assert_eq!(fixture.harness.stored(&ready.id).await, ready);
    fixture.database.drop().await.unwrap();
}

struct ObserveRetainedOutput {
    inner: Arc<dyn SandboxAdapter>,
    updates: std::sync::OnceLock<mpsc::Sender<ConversationUpdate>>,
}

#[async_trait::async_trait]
impl SandboxAdapter for ObserveRetainedOutput {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        self.inner.capabilities()
    }

    fn home_volumes(&self) -> Option<&dyn layer3_adapter::HomeVolumeStore> {
        self.inner.home_volumes()
    }

    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<()> {
        self.inner.verify_retained_home_route(handle, home)
    }

    async fn provision(&self, spec: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(spec).await
    }

    async fn inspect_runtime(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        self.inner.inspect_runtime(request).await
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
        self.inner.runtime_status(handle).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        fence: u64,
        request: &layer3_adapter::AgentOpenRequest,
        conversation: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let channel = self
            .inner
            .reconnect_agent(handle, fence, request, conversation, updates.clone())
            .await?;
        self.updates
            .set(updates)
            .expect("exactly one retained reconnect");
        Ok(channel)
    }

    async fn resources(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        self.inner.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}
