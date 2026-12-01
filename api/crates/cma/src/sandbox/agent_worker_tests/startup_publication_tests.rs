use super::*;

use layer2_core::sandbox::store::{AgentStopRequest, SandboxStoreError};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{ConversationChannel, RuntimeObservation};

pub(super) mod aborted;

type CommitTrace = Arc<Mutex<Vec<(mongodb::bson::Document, i64)>>>;

struct ReadbackPause {
    agent_id: AgentId,
    fence: i64,
    ready_transaction: Option<(mongodb::bson::Document, i64)>,
    entered: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

fn writes_ready_receipt(command: &mongodb::bson::Document, pause: &ReadbackPause) -> bool {
    command.get_str("update").ok() == Some("agents")
        && command.get_str("comment").ok() == Some("lifecycle.transition")
        && command.get_array("updates").is_ok_and(|updates| {
            updates
                .iter()
                .filter_map(mongodb::bson::Bson::as_document)
                .any(|update| {
                    update.get_document("q").is_ok_and(|query| {
                        query.get_str("_id").ok() == Some(pause.agent_id.as_str())
                            && query.get_i64("op_lease.op_fence").ok() == Some(pause.fence)
                    }) && update
                        .get_document("u")
                        .and_then(|mutation| mutation.get_document("$set"))
                        .is_ok_and(|fields| {
                            fields.contains_key("startup_ready_receipt.sandbox_event")
                        })
                })
        })
}

async fn wait_for_majority_ready(database: &mongodb::Database, agent_id: &AgentId) {
    use mongodb::bson::{doc, Document};
    use mongodb::options::ReadConcern;

    let agents = database.collection::<Document>("agents");
    let filter = doc! {
        "_id": agent_id.as_str(),
        "status": "ready",
        "startup_ready_receipt.sandbox_event": {"$exists": true},
    };
    while agents
        .find_one(filter.clone())
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .is_none()
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Interleaving {
    ObserveOnly,
    FirstPrompt,
    Stop,
    Holder,
    Fence,
    Expire,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum StartupEffect {
    RuntimeStatus,
    OpenComplete,
    PrepareResources,
    Attach,
}

pub(super) struct InterleavingBackend {
    backend: InMemoryHostedBackend,
    store: Arc<InMemorySandboxStore>,
    agent: Agent,
    operation: StartupEffect,
    now: SystemTime,
    calls: AtomicUsize,
    pub(super) adoptions: AtomicUsize,
    action: Interleaving,
}

impl InterleavingBackend {
    pub(super) fn matching_calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn completed(&self, operation: StartupEffect) {
        if operation != self.operation || self.calls.fetch_add(1, Ordering::SeqCst) != 0 {
            return;
        }
        if matches!(self.action, Interleaving::ObserveOnly) {
            return;
        }
        if matches!(self.action, Interleaving::Expire) {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let stamp = rfc3339_at(self.now + Duration::from_secs(2));
        let result = self
            .store
            .admit_agent_reusing_profile(AgentAdmission {
                binding: None,
                created_by: None,
                owner: self.agent.owner.clone(),
                workspace_id: self.agent.workspace_id.clone(),
                agent_id: AgentId::generate(),
                worktree_id: WorktreeId::generate(),
                profile: self.agent.profile.clone(),
                capabilities: self.agent.capabilities.clone(),
                title: None,
                first_message: Some(
                    FirstMessageRecord::new("trigger-race", "Inspect the workspace", &stamp)
                        .unwrap(),
                ),
                origin: AgentOrigin::Trigger {
                    trigger_id: "trigger-race".into(),
                    launch_id: "launch-race".into(),
                },
                creation_key: "trigger-race".into(),
                event_at: stamp,
            })
            .await
            .unwrap();
        assert!(matches!(result, AgentAdmissionResult::Existing(_)));
        let mut current = self.store.get_agent(&self.agent.id).await.unwrap().unwrap();
        match self.action {
            Interleaving::ObserveOnly => unreachable!(),
            Interleaving::FirstPrompt => {
                current.title = Some("Owner's title during startup".into());
            }
            Interleaving::Stop => {
                self.store
                    .schedule_agent_stop(AgentStopRequest {
                        target: AgentControlTarget::from(&current),
                        reason: AgentStopReason::Owner,
                        requested_at: rfc3339_at(self.now + Duration::from_secs(2)),
                    })
                    .await
                    .unwrap();
                return;
            }
            Interleaving::Holder => {
                current.work.lease.as_mut().unwrap().holder = "new-worker".into()
            }
            Interleaving::Fence => {
                current.work.lease.as_mut().unwrap().fence += 1;
                current.work.next_fence += 1;
            }
            Interleaving::Expire => unreachable!(),
        }
        let revision = current.revision;
        current.revision += 1;
        self.store.save_agent(revision, current).await.unwrap();
    }
}

#[async_trait::async_trait]
impl HostedBackend for InterleavingBackend {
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
        self.adoptions.fetch_add(1, Ordering::SeqCst);
        self.backend.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        let runtime_status = matches!(&request, RequestFrame::RuntimeStatus(_));
        let response = self.backend.exchange(handle, request).await?;
        if runtime_status {
            self.completed(StartupEffect::RuntimeStatus).await;
        }
        Ok(response)
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        let response = self.backend.exchange_mutation(handle, request).await?;
        match request {
            HostedMutation::OpenComplete(_) => self.completed(StartupEffect::OpenComplete).await,
            HostedMutation::PrepareResources(_) => {
                self.completed(StartupEffect::PrepareResources).await
            }
            _ => {}
        }
        Ok(response)
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        let response = self
            .backend
            .attach_agent(handle, slot, fence, conversation_id, cwd, settings, updates)
            .await?;
        self.completed(StartupEffect::Attach).await;
        Ok(response)
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.backend.teardown(handle).await
    }
}

pub(super) fn interleave(
    harness: &mut Harness,
    agent: &Agent,
    operation: StartupEffect,
    action: Interleaving,
) -> Arc<InterleavingBackend> {
    let backend = Arc::new(InterleavingBackend {
        backend: harness.backend.clone(),
        store: harness.store.clone(),
        agent: agent.clone(),
        operation,
        now: harness.now,
        calls: AtomicUsize::new(0),
        adoptions: AtomicUsize::new(0),
        action,
    });
    let adapter = Arc::new(CodexAdapter::new(
        backend.clone(),
        CodexSandboxSpec::default(),
    ));
    let mut config = AgentWorkerConfig::new("agent-worker", DEPLOYMENT_ID);
    config.lease_duration = Duration::from_secs(30);
    config.open_timeout = Duration::from_secs(10);
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: harness.store.clone(),
            adapter,
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        config,
    );
    backend
}

#[tokio::test(start_paused = true)]
async fn first_prompt_attached_before_sign_in_notice_preserves_both_logs() {
    let mut harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let mut agent = super::sign_in_tests::opening_agent(&harness, "notice-race").await;
    let parent = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let backend = interleave(
        &mut harness,
        &agent,
        StartupEffect::OpenComplete,
        Interleaving::FirstPrompt,
    );
    let (sender, receiver) = mpsc::channel(4);
    let opening = async {
        backend.completed(StartupEffect::OpenComplete).await;
        sender
            .send(ConversationUpdate::SignInRequired {
                url: "https://login.example.test/device".into(),
                code: None,
                message: None,
            })
            .await
            .unwrap();
        tokio::task::yield_now().await;
        Ok(ConversationChannel {
            input: ConversationInputSender::spawn(4, |_| async { Ok(()) }),
            conversation_id: Some("notice-native".into()),
        })
    };
    harness
        .worker
        .await_startup_open(
            &mut agent,
            &parent,
            receiver,
            opening,
            Duration::from_secs(10),
            harness.now,
        )
        .await
        .unwrap();
    let current = harness.stored(&agent.id).await;
    assert_eq!(backend.matching_calls(), 1);
    assert_eq!(current, agent);
    assert_eq!(
        current.conversation.first_message.as_ref().unwrap().text,
        "Inspect the workspace"
    );
    assert_eq!(
        current.title.as_deref(),
        Some("Owner's title during startup")
    );
    assert!(current.conversation.conversation_id.is_none());
    assert_eq!(current.status, AgentStatus::Starting);
    assert!(current.ready_at.is_none());
    assert_eq!(current.work.cleanup_debt.len(), 1);
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::FirstMessageChanged { .. }))
            .count(),
        1
    );
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::SignInRequired { .. }))
            .count(),
        1
    );
}

async fn claimed_startup(harness: &Harness) -> (Agent, Sandbox) {
    let admitted = harness.admit("publication-fence", vec![]).await;
    let current = harness
        .store
        .claim_agent_work(
            &admitted.id,
            "agent-worker",
            rfc3339_at(harness.now),
            rfc3339_at(harness.now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let parent = harness
        .store
        .get_sandbox(&current.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    (current, parent)
}

pub(super) async fn completed_open_cannot_publish_after_parent_or_lease_custody_changes() {
    use super::first_message_contention_tests::scoped_startup;
    use mongodb::bson::{doc, Document};
    use mongodb::Client;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for change in [
        "parent-retire",
        "parent-pause",
        "runtime",
        "holder",
        "fence",
        "expiry",
    ] {
        let fixture = scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        let agent = fixture
            .harness
            .admit_with_first_message(
                "stale-open-witness",
                Vec::new(),
                Some("Retain original input"),
            )
            .await;
        let command = fixture.command(&agent).await.unwrap();
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture
            .harness
            .backend
            .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
        tokio::time::timeout(Duration::from_secs(10), async {
            let startup = fixture.try_run_startup_if_due(&agent.id);
            tokio::pin!(startup);
            tokio::select! {
                settled = settled => settled.expect("native Open must complete"),
                finished = &mut startup => panic!("startup returned before Open reply: {finished:?}"),
            }
            // Simulate a competing write at the persistence boundary while the
            // exact Open receipt is held off the wire.
            let (collection, filter, changes) = match change {
                "parent-retire" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "retiring", "record.status": "retiring"},
                ),
                "parent-pause" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "pausing", "record.status": "pausing"},
                ),
                "runtime" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"record.runtime.runtime_id": "replacement-runtime"},
                ),
                "holder" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.owner_member": "successor-manager"},
                ),
                "fence" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.op_fence": i64::try_from(lease.op_fence + 1).unwrap()},
                ),
                "expiry" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.lease_until_ms": 0_i64},
                ),
                _ => unreachable!(),
            };
            assert_eq!(
                fixture
                    .database
                    .collection::<Document>(collection)
                    .update_one(filter, doc! {"$set": changes})
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
            release.send(()).unwrap();
            let result = startup.await;
            assert!(
                !matches!(result, Ok(Some(super::super::agent_worker::ScheduleOutcome::Completed))),
                "{change}: stale Open published Ready"
            );
        }).await.expect("bounded startup guard");
        let stored = fixture.harness.stored(&agent.id).await;
        assert_eq!(stored.status, AgentStatus::Starting, "{change}");
        assert!(stored.conversation.conversation_id.is_none(), "{change}");
        assert_eq!(fixture.command(&agent).await.unwrap(), command, "{change}");
        assert!(fixture.wake.is_empty(), "{change}");
        assert!(
            fixture.harness.backend.prompt_acceptances().is_empty(),
            "{change}"
        );
        assert_eq!(
            fixture
                .harness
                .backend
                .snapshot(&fixture.harness.runtime)
                .await
                .unwrap()
                .agents
                .len(),
            1,
            "{change}"
        );
        fixture.database.drop().await.unwrap();
    }
}
