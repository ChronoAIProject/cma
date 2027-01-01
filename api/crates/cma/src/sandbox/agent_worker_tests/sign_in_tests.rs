use super::ledger_hold_tests::{
    expire_custody_for_takeover, request_identity, scoped_receiver, ReceiverEffect,
};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::store::agent_log_segments::startup_failure::tests::configure_funding;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentCommandStore as _};
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use layer3_adapter::ConversationChannel;
use mongodb::bson::{doc, DateTime, Document};
use std::sync::atomic::AtomicBool;

pub(super) async fn exercise_startup_sign_in(
    timeout: bool,
    first_prompt: bool,
    lose_notice_reply: bool,
) {
    const PROMPT: &str = "Inspect the workspace";
    let (fixture, backend) = scoped_receiver().await;
    let h = &fixture.harness;
    let mut sandbox = h
        .store
        .get_sandbox(&h.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.profile.content.model_access = ModelAccess::OwnCredentials;
    sandbox.credential.sign_in = SandboxSignInState::Complete;
    sandbox.revision += 1;
    h.store.save_sandbox(revision, sandbox).await.unwrap();
    h.backend.record_receiver_observations();
    let initial = if first_prompt {
        configure_funding(&fixture.database, &h.workspace.owner).await;
        h.admit_with_first_message("sign-in-prompt", Vec::new(), Some(PROMPT))
            .await
    } else {
        h.admit("sign-in", Vec::new()).await
    };
    let admitted = fixture.lease(&initial.id).await;
    let deadline = if timeout {
        // Put the existing lease near its deadline before execution begins.
        let deadline = DateTime::now().timestamp_millis() + 5_000;
        let changed = fixture
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": initial.id.as_str(), "op_lease.op_id": &admitted.op_id},
                doc! {"$set": {"op_lease.deadline_at_ms": deadline}},
            )
            .await
            .unwrap();
        assert_eq!(changed.modified_count, 1);
        deadline
    } else {
        admitted.deadline_at_ms
    };
    let commands = fixture.database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": initial.id.as_str()};
    let command = commands.find_one(command_filter.clone()).await.unwrap();
    let receipt = if first_prompt {
        let command = command.as_ref().unwrap();
        assert_eq!(command.get_str("status").unwrap(), "pending_startup");
        let command_id = AgentCommandId(command.get_str("_id").unwrap().to_owned());
        let admitted = h.store.get_command(&command_id).await.unwrap().unwrap();
        assert_eq!(admitted.receipt.envelope.agent_id, initial.id);
        assert_eq!(
            admitted.receipt.envelope.command,
            AgentCommand::message(PROMPT)
        );
        Some(admitted.receipt)
    } else {
        assert!(command.is_none());
        None
    };
    let notice = OpenAgentSignInNotice {
        url: "https://login.example.test/device".into(),
        code: Some("fixture-code".into()),
        message: Some("Continue sign-in".into()),
    };
    let release = backend.require_sign_in(
        notice.clone(),
        lose_notice_reply,
        Arc::new(AtomicBool::new(true)),
    );
    let candidate = fixture.candidate(&initial.id).await;
    let see_challenge = async {
        let entry = loop {
            let logs = h
                .store
                .agent_log(&initial.id, initial.conversation.last_seq, 20)
                .await
                .unwrap();
            if let Some(entry) = logs
                .into_iter()
                .find(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
            {
                break entry;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let visible = h.stored(&initial.id).await;
        let parent = h
            .store
            .get_sandbox(&initial.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let lease = fixture.lease(&initial.id).await;
        assert_eq!(parent.credential.sign_in, SandboxSignInState::Required);
        assert_eq!(
            entry.kind,
            AgentLogKind::SignInRequired {
                url: notice.url,
                code: notice.code,
                message: notice.message
            }
        );
        assert_eq!(visible.status, AgentStatus::Starting);
        assert!(visible.conversation.conversation_id.is_none());
        assert!(visible.ready_at.is_none());
        assert_eq!(visible.conversation.last_seq, entry.seq);
        assert_eq!(lease.op_id, admitted.op_id);
        assert_eq!(lease.originating_fence(), admitted.originating_fence());
        assert_eq!(lease.deadline_at_ms, deadline);
        let row = fixture.row(&initial.id).await;
        assert!(row.get_document("startup_open_payload").is_ok());
        assert_eq!(
            commands.find_one(command_filter.clone()).await.unwrap(),
            command
        );
        assert!(h.backend.prompt_acceptances().is_empty());
        if let Some(receipt) = &receipt {
            assert!(visible.conversation.first_message.is_none());
            let pending = h
                .store
                .get_command(&receipt.envelope.command_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&pending.receipt, receipt);
        }
        if timeout {
            // The five-second lease starts after the fixture sets the deadline.
            // Expire it at the deadline, before the incumbent can reserve Purge.
            let changed = fixture
                .database
                .collection::<Document>("agents")
                .update_one(
                    doc! {
                        "_id": initial.id.as_str(),
                        "op_lease.op_id": &lease.op_id,
                        "op_lease.op_fence": i64::try_from(lease.op_fence).unwrap(),
                        "op_lease.phase": "executing",
                        "op_lease.lease_until_ms": lease.lease_until_ms,
                    },
                    doc! {"$set": {"op_lease.lease_until_ms": deadline}},
                )
                .await
                .unwrap();
            assert_eq!(changed.matched_count, 1);
        } else {
            release.notify_one();
        }
    };
    let (outcome, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(fixture.run(&candidate), see_challenge)
    })
    .await
    .expect("startup must expose the challenge before authentication completes");
    let settled = if timeout && outcome == ScheduleOutcome::Idle {
        let state = h.stored(&initial.id).await;
        let expired = fixture.lease(&initial.id).await;
        assert_eq!(state.status, AgentStatus::Starting);
        assert_eq!(expired.op_id, admitted.op_id);
        assert_eq!(expired.deadline_at_ms, deadline);
        assert!(DateTime::now().timestamp_millis() >= deadline);
        assert_eq!(backend.count(ReceiverEffect::Open), 1);
        assert_eq!(backend.count(ReceiverEffect::Purge), 0);
        expire_custody_for_takeover(&fixture, &initial, &expired).await;
        fixture.run(&candidate).await
    } else {
        outcome
    };
    assert_eq!(settled, ScheduleOutcome::Completed);
    let after = h.stored(&initial.id).await;
    let logs = h.store.agent_log(&initial.id, 0, 40).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
            .count(),
        1,
    );
    if let Some(receipt) = &receipt {
        assert_eq!(
            commands
                .count_documents(command_filter.clone())
                .await
                .unwrap(),
            1
        );
        let settled = h
            .store
            .get_command(&receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&settled.receipt, receipt);
        assert!(logs
            .iter()
            .all(|entry| !matches!(entry.kind, AgentLogKind::FirstMessageChanged { .. })));
    }
    assert_eq!(backend.count(ReceiverEffect::Open), 1);
    let mutations = backend.mutations();
    let open = mutations
        .iter()
        .find(|request| {
            matches!(
                request,
                layer3_adapter::hosted::HostedMutation::OpenComplete(_)
            )
        })
        .unwrap();
    assert_eq!(
        request_identity(open).1,
        admitted
            .effect_keys(initial.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str()
    );
    if timeout {
        assert_eq!(after.status, AgentStatus::Failed);
        assert!(after.conversation.conversation_id.is_none());
        assert_eq!(backend.count(ReceiverEffect::Purge), 1);
        assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
        assert_eq!(backend.count(ReceiverEffect::Open), 1);
        if first_prompt {
            assert_eq!(
                commands
                    .find_one(command_filter)
                    .await
                    .unwrap()
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "failed"
            );
        }
    } else {
        assert_eq!(after.status, AgentStatus::Ready);
        assert!(after.conversation.conversation_id.is_some());
        let parent = h
            .store
            .get_sandbox(&initial.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parent.credential.sign_in, SandboxSignInState::Complete);
        if first_prompt {
            assert_eq!(
                commands
                    .find_one(command_filter)
                    .await
                    .unwrap()
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "queued"
            );
        }
    }
    fixture.database.drop().await.unwrap();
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
    let mut fixture = Fixture::new(client).await;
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
    install_mongo_worker(&mut fixture);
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
    inner: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    updates: std::sync::OnceLock<mpsc::Sender<ConversationUpdate>>,
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for ObserveRetainedOutput {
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
        retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let channel = self
            .inner
            .reconnect_agent(
                handle,
                fence,
                request,
                retained_settings,
                conversation,
                updates.clone(),
            )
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
