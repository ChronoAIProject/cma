use super::*;
use crate::sandbox::live_agent_stopper::DurableAgentControlReceipt;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{RestartAgentRequest, RuntimeIdentity};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AgentSlot, ContentBlock, ConversationChannel, PromptIdentity, RuntimeObservation,
};
use std::sync::atomic::{AtomicBool, AtomicUsize};

struct RuntimeBoundary {
    backend: InMemoryHostedBackend,
    prompts: Arc<Mutex<Vec<ConversationInput>>>,
    lose_prompt_response: bool,
    stop_receipts: Arc<Mutex<Vec<ObservedStop>>>,
    restart_attempts: AtomicUsize,
    restart_supported: Arc<AtomicBool>,
    replay_restart_history: bool,
    touch_sandbox_on_restart: Option<(Arc<MongoSandboxStore>, layer2_core::SandboxId)>,
    restarted_sessions: Arc<Mutex<Vec<RestartedSession>>>,
}

struct ObservedStop {
    runtime: RuntimeHandle,
    receipt: DurableAgentControlReceipt,
}

struct RestartedSession {
    runtime: RuntimeHandle,
    request: RestartAgentRequest,
    receipt: DurableAgentControlReceipt,
    replay_history: bool,
    replay: Option<tokio::task::JoinHandle<layer3_adapter::Result<()>>>,
}

impl RuntimeBoundary {
    fn assert_stopped(&self, runtime: &RuntimeHandle, sandbox: &Sandbox, agent: &Agent) {
        let stops = self.stop_receipts.lock().unwrap();
        let [stop] = stops.as_slice() else {
            panic!("expected exactly one typed Stop acknowledgement");
        };
        let DurableAgentControlReceipt::Stop {
            provenance,
            response,
        } = &stop.receipt
        else {
            panic!("expected a durable Stop receipt");
        };
        assert_eq!(&stop.runtime, runtime);
        assert_eq!(response.receipt.slot.0, agent.id.as_str());
        assert_eq!(response.receipt.live_processes, 0);
        assert_control_runtime(&provenance.runtime, sandbox);
        assert_eq!(
            provenance.workspace_id.as_deref(),
            Some(agent.workspace_id.as_str())
        );
    }

    fn assert_restart_not_dispatched(&self) {
        assert_eq!(
            self.restart_attempts.load(Ordering::SeqCst),
            0,
            "restart admission refusal must precede the typed receiver call"
        );
    }

    async fn wait_for_restart_replay(&self) {
        let replay = {
            let mut restarts = self.restarted_sessions.lock().unwrap();
            let [restart] = restarts.as_mut_slice() else {
                panic!("expected exactly one typed Restart acknowledgement");
            };
            restart
                .replay
                .take()
                .expect("Restart opened a replay stream")
        };
        replay.await.unwrap().unwrap();
    }

    fn assert_restarted(
        &self,
        runtime: &RuntimeHandle,
        sandbox: &Sandbox,
        agent: &Agent,
        worktree_path: &str,
    ) {
        let restarts = self.restarted_sessions.lock().unwrap();
        let [restart] = restarts.as_slice() else {
            panic!("expected exactly one typed Restart acknowledgement");
        };
        let DurableAgentControlReceipt::Restart {
            provenance,
            response,
        } = &restart.receipt
        else {
            panic!("expected a durable Restart receipt");
        };
        assert_eq!(&restart.runtime, runtime);
        assert_eq!(response.receipt.reopened.agent_id.0, agent.id.as_str());
        assert_eq!(
            response.receipt.reopened.conversation_id.0.as_ref(),
            agent.conversation.conversation_id.as_deref().unwrap()
        );
        assert_eq!(restart.request.request.agent.cwd, worktree_path);
        assert_control_runtime(&provenance.runtime, sandbox);
        assert_eq!(
            provenance.workspace_id.as_deref(),
            Some(agent.workspace_id.as_str())
        );
    }
}

fn assert_control_runtime(observed: &RuntimeIdentity, sandbox: &Sandbox) {
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(observed.sandbox_id, sandbox.id.as_str());
    assert_eq!(observed.boot_id, runtime.boot_id.as_deref().unwrap());
    assert_eq!(observed.generation, runtime.provision_generation.unwrap());
    assert_eq!(observed.home_identity, home.identity().unwrap());
}

#[async_trait::async_trait]
impl HostedBackend for RuntimeBoundary {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.backend.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.backend.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.backend.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if matches!(request, HostedMutation::Restart(_)) {
            self.restart_attempts.fetch_add(1, Ordering::SeqCst);
            if !self.restart_supported.load(Ordering::SeqCst) {
                return Err(AdapterError::Unsupported(
                    "fixture Restart unavailable".into(),
                ));
            }
        }
        let response = self.backend.exchange_mutation(handle, request).await?;
        match (request, &response) {
            (HostedMutation::Stop(stop), HostedMutationReceipt::Stop(response)) => {
                let receipt = DurableAgentControlReceipt::stop(stop, response.clone())?;
                self.stop_receipts.lock().unwrap().push(ObservedStop {
                    runtime: handle.clone(),
                    receipt,
                });
            }
            (HostedMutation::Restart(restart), HostedMutationReceipt::Restart(response)) => {
                let receipt = DurableAgentControlReceipt::restart(restart, response.clone())?;
                self.restarted_sessions
                    .lock()
                    .unwrap()
                    .push(RestartedSession {
                        runtime: handle.clone(),
                        request: restart.clone(),
                        receipt,
                        replay_history: self.replay_restart_history,
                        replay: None,
                    });
            }
            _ => {}
        }
        Ok(response)
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let channel = self
            .backend
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                cwd,
                settings,
                updates.clone(),
            )
            .await?;
        let replay_history = self
            .restarted_sessions
            .lock()
            .unwrap()
            .iter_mut()
            .find(|session| {
                let agent = &session.request.request.agent;
                &session.runtime == handle
                    && &agent.agent_id == slot
                    && agent.conversation_id.0.as_ref() == conversation
                    && agent.cwd == cwd
            })
            .is_some_and(|session| std::mem::take(&mut session.replay_history));
        if let Some((store, sandbox_id)) = self
            .touch_sandbox_on_restart
            .as_ref()
            .filter(|_| replay_history)
        {
            let mut sandbox = store.get_sandbox(sandbox_id).await.unwrap().unwrap();
            let previous = sandbox.revision;
            sandbox.revision += 1;
            sandbox.last_activity_at = rfc3339_at(SystemTime::now() + Duration::from_secs(1));
            store.save_sandbox(previous, sandbox).await.unwrap();
        }
        if replay_history {
            let conversation = channel.conversation_id.clone().unwrap();
            // The recorder can acknowledge output only after the channel is attached.
            let replay = tokio::spawn(async move {
                owner_stop::replay_retained_history(&conversation, &updates).await
            });
            let mut sessions = self.restarted_sessions.lock().unwrap();
            let [session] = sessions.as_mut_slice() else {
                panic!("expected exactly one typed Restart before replay");
            };
            assert!(session.replay.replace(replay).is_none());
        }
        let prompts = self.prompts.clone();
        let lose_response = self.lose_prompt_response;
        let input = ConversationInputSender::spawn(1, move |input| {
            let sender = channel.input.clone();
            let prompts = prompts.clone();
            async move {
                let task = matches!(
                    &input,
                    ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
                )
                .then(|| input.clone());
                sender.send(input).await?;
                if let Some(task) = task {
                    prompts.lock().unwrap().push(task);
                    if lose_response {
                        return Err(AdapterError::Unavailable(
                            "isolated runtime prompt response lost".into(),
                        ));
                    }
                }
                Ok(())
            }
        });
        Ok(ConversationChannel {
            input,
            conversation_id: channel.conversation_id,
        })
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

async fn replace_worker(
    harness: &mut Harness<MongoSandboxStore>,
    client: &mongodb::Client,
    database: &mongodb::Database,
    holder: &str,
) {
    let store = Arc::new(
        MongoSandboxStore::open(client, database.name())
            .await
            .unwrap(),
    );
    let registry = Arc::new(LiveAgentRegistry::default());
    let updates = DurableAgentUpdateRecorder::new(store.clone());
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: updates.clone(),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
        },
        AgentWorkerConfig::new(holder, DEPLOYMENT_ID),
    );
    harness.store = store;
    harness.registry = registry;
    harness.updates = updates;
}

async fn first_message(service: &Router, identity: &AgentId) -> Value {
    serde_json::from_str(
        &cross_interface_tests::read(service, &format!("/api/v1/agents/{identity}")).await,
    )
    .unwrap()
}

async fn exercise_restart(phase: &str) {
    let (client, database, mut harness) = isolated_environment().await;
    let prompts = Arc::new(Mutex::new(vec![]));
    harness.adapter = Arc::new(CodexAdapter::new(
        Arc::new(RuntimeBoundary {
            backend: harness.backend.clone(),
            prompts: prompts.clone(),
            lose_prompt_response: phase == "uncertain",
            stop_receipts: Arc::default(),
            restart_attempts: AtomicUsize::default(),
            restart_supported: Arc::new(AtomicBool::new(false)),
            replay_restart_history: false,
            touch_sandbox_on_restart: None,
            restarted_sessions: Arc::default(),
        }),
        CodexSandboxSpec::default(),
    ));
    replace_worker(&mut harness, &client, &database, "task-before-restart").await;
    let service = router(&harness, &database, &client).await;
    let original = "  比较三个工具\n保留原文。  ";
    let body =
        json!({"name":"New task", "workspace_id":harness.workspace.id, "initial_message":original});
    let (status, receipt) = create(&service, &body, "restart-task").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let identity = admitted_identity(&service, &receipt).await;
    let command =
        first_task::BoundFirstTask::open(&harness, &identity, "command-before-restart").await;
    let expected = match phase {
        "queued" => "queued",
        "uncertain" => "recovery_required",
        _ => "write_confirmed",
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let detail = first_message(&service, &identity).await;
            if (phase != "queued" || detail["status"] == "ready")
                && detail["first_message"]["state"] == expected
            {
                break;
            }
            harness
                .worker
                .run_one(&identity, SystemTime::now())
                .await
                .unwrap();
            if phase != "queued" {
                command.run().await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        prompts.lock().unwrap().len(),
        usize::from(phase != "queued")
    );
    let admitted_conversation = harness.stored(&identity).await.conversation;
    let admitted_message = admitted_conversation.first_message.as_ref().unwrap();
    assert_eq!(admitted_message.text, original);
    harness.registry.fence(&identity, None, u64::MAX);
    drop(service);
    replace_worker(&mut harness, &client, &database, "task-after-restart").await;
    let restarted = router(&harness, &database, &client).await;
    let (status, replay) = create(&restarted, &body, "restart-task").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay["id"], receipt["id"]);
    assert_eq!(admitted_identity(&restarted, &replay).await, identity);
    let recovered =
        first_task::BoundFirstTask::open(&harness, &identity, "command-after-restart").await;
    assert_eq!(recovered.receipt(), command.receipt());
    drop(command);
    for _attempt in 0..8 {
        harness
            .worker
            .run_one(&identity, SystemTime::now())
            .await
            .unwrap();
        recovered.run().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let detail = first_message(&restarted, &identity).await;
    let conversation = harness.stored(&identity).await.conversation;
    let retained_message = conversation.first_message.as_ref().unwrap();
    assert_eq!(retained_message.text, original);
    assert_eq!(retained_message.origin_key, admitted_message.origin_key);
    assert_eq!(
        retained_message.payload_sha256,
        admitted_message.payload_sha256
    );
    if phase != "queued" {
        assert_eq!(retained_message.attempt, admitted_message.attempt);
        assert_eq!(
            retained_message.dispatch_generation,
            admitted_message.dispatch_generation
        );
        assert_eq!(
            retained_message.turn_sequence,
            admitted_message.turn_sequence
        );
    }
    assert_eq!(detail["first_message"]["purpose"], "task");
    assert_eq!(
        detail["first_message"]["state"],
        if phase == "uncertain" {
            "recovery_required"
        } else {
            "write_confirmed"
        }
    );
    let transcript: Value = serde_json::from_str(
        &cross_interface_tests::read(&restarted, &format!("/api/v1/agents/{identity}/transcript"))
            .await,
    )
    .unwrap();
    let turns = transcript["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1, "{transcript}");
    assert_eq!(turns[0]["owner_message"], original);
    let dispatched_conversation = if phase == "queued" {
        &conversation
    } else {
        &admitted_conversation
    };
    {
        let observed = prompts.lock().unwrap();
        let [ConversationInput::RecoverablePrompt { content, prompt_id }] = observed.as_slice()
        else {
            panic!("expected exactly one identified runtime prompt");
        };
        assert!(matches!(content.as_slice(), [ContentBlock::Text(text)] if text.text == original));
        assert_eq!(
            prompt_id,
            &PromptIdentity::new(
                dispatched_conversation.conversation_id.as_deref().unwrap(),
                dispatched_conversation.runtime_generation.unwrap(),
                turns[0]["turn_sequence"].as_u64().unwrap(),
            )
        );
    }
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn initial_task_public_worker_restart_before_dispatch_keeps_one_task() {
    exercise_restart("queued").await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn initial_task_public_worker_restart_after_dispatch_does_not_resend() {
    exercise_restart("confirmed").await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn initial_task_public_uncertain_runtime_write_requires_recovery_without_resend() {
    exercise_restart("uncertain").await;
}

mod owner_stop;
mod workspace_removal;

fn synthetic_stop_acknowledgement(
    current: &Agent,
    claim: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> DurableAgentControlReceipt {
    use layer3_adapter::wire::v4::{MutationProvenance, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;

    DurableAgentControlReceipt::Stop {
        provenance: MutationProvenance {
            originating_fence: claim.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: current.sandbox_id.to_string(),
                generation: 1,
                boot_id: "test-boot".into(),
                home_identity: "test-home".into(),
            },
            workspace_id: Some(current.workspace_id.to_string()),
        },
        response: FencedReceipt::new(
            claim.op_fence,
            StopAgentReceipt {
                rt_op_id: claim
                    .effect_keys(current.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .to_string(),
                slot: AgentSlot::new(current.id.as_str()),
                live_processes: 0,
            },
        ),
    }
}
