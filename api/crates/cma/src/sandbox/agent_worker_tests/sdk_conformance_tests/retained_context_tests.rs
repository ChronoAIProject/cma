use super::super::first_message_contention_tests::scoped_startup::Fixture;
use super::cross_interface_tests::{authenticated, Route};
use super::*;
use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, ScopedAgentConnections, ScopedAgentOperations,
};
use crate::sandbox::agent_worker::{ConnectionSweep, ScheduleOutcome};
use crate::sandbox::live_agents::OnDemandAttachments;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    execution_authority, Authority, Member, OwnershipCoordinator, OwnershipStore, OwnershipToken,
    WorkScope, PROTOCOL_VERSION,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
use layer2_core::sandbox::store::{
    AgentLogPublicationIdentity, AgentLogStore, AgentStartupReady, SandboxStoreError,
};
use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationIntent, RetainedChoiceWarning};
use layer3_adapter::{AgentOpenRequest, ConversationSettingsSupport, RetainedChoiceRestore};
use mongodb::Client;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;
use tower::ServiceExt;

mod live_owner;

const WRITER: &str = "context-successor";
const GUIDANCE: &str = "Keep the test workspace unchanged.";

#[derive(Clone, Copy)]
enum Boundary {
    BeforeNativeWrite,
    LostReceipt,
    TransientReconnect,
    StaleReceipt,
    RetainedChoices,
    RetainedChoicesAndReloadRefused,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_takeover_recovers_the_keyed_response_once() {
    context_takeover(Boundary::BeforeNativeWrite).await;
    context_takeover(Boundary::LostReceipt).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_transient_reconnect_keeps_the_fence_and_writer_unpublished() {
    context_takeover(Boundary::TransientReconnect).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_stale_receipt_keeps_the_fence_and_writer_unpublished() {
    context_takeover(Boundary::StaleReceipt).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_application_supersedes_early_choice_refusal() {
    context_takeover(Boundary::RetainedChoices).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_reload_refusal_preserves_one_choice_notice() {
    context_takeover(Boundary::RetainedChoicesAndReloadRefused).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_context_recovers_between_ready_and_startup_attachment() {
    let mut fixture = Fixture::new(
        Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap(),
    )
    .await;
    let harness = &mut fixture.harness;
    let store = harness.store.clone();
    let native = Arc::new(NativeContext::default());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: harness.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: harness.registry.clone(),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
        },
        AgentWorkerConfig::new(fixture.coordinator.instance_id.clone(), DEPLOYMENT_ID)
            .with_ownership(Some(fixture.coordinator.clone())),
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: Arc::new(RefreshBeforeStartupAttachment {
                    store: store.clone(),
                    adapter: harness.adapter.clone(),
                    registry: harness.registry.clone(),
                    updates: harness.updates.clone(),
                    native: native.clone(),
                }),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    harness.worker = worker;

    let admitted = fixture
        .admit("context-before-startup-attachment", None)
        .await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = fixture.stored(&admitted.id).await;
    assert!(fixture.is_attached(&Harness::target(&ready)));
    assert_eq!(ready.conversation.managed_guidance_revision, 1);
    assert_eq!(
        ready.conversation.operation.unwrap().state,
        AgentOperationDelivery::ExecutionObserved
    );
    assert_eq!(native.effects.load(Ordering::SeqCst), 1);
    fixture.database.drop().await.unwrap();
}

struct RefreshBeforeStartupAttachment {
    store: Arc<MongoSandboxStore>,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    registry: Arc<LiveAgentRegistry>,
    updates: Arc<DurableAgentUpdateRecorder>,
    native: Arc<NativeContext>,
}

#[async_trait::async_trait]
impl ScopedAgentConnections for RefreshBeforeStartupAttachment {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        panic!("the startup path must recover the refresh before a sweep")
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        panic!("the startup path must recover the refresh before a sweep")
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let authority = execution_authority().expect("startup owns the Agent");
        let ready = self
            .store
            .get_agent(&receipt.agent_id)
            .await
            .unwrap()
            .unwrap();
        let target = Harness::target(&ready);
        assert!(self.registry.target_is_attached(&target));
        let pending = fence_context(
            &self.store,
            &self.registry,
            &self.updates,
            &authority,
            &ready,
            Boundary::BeforeNativeWrite,
            &self.native,
        )
        .await;
        self.registry.detach_owner(&authority.token);

        let replacement = AgentWorker::new(
            AgentWorkerDependencies {
                store: self.store.clone(),
                adapter: Arc::new(ContextReconnect {
                    inner: self.adapter.clone(),
                    native: self.native.clone(),
                    transient: false,
                    revoke_on_receipt: None,
                    choice_restore: RetainedChoiceRestore::NotAttempted,
                    reload_refused: false,
                    store: self.store.clone(),
                    registry: self.registry.clone(),
                    target,
                    sequence: pending.conversation.operation.unwrap().sequence,
                }),
                skills: Arc::new(EmptyAgentSkillResolver),
                updates: self.updates.clone(),
                operations: AgentOperationService::new(self.store.clone(), self.registry.clone()),
                registry: self.registry.clone(),
            },
            AgentWorkerConfig::new(authority.token.instance_id.clone(), DEPLOYMENT_ID),
        );
        let connections = replacement.scoped_connections(self.store.clone());
        let mut stale = receipt.clone();
        stale.open_request_sha256 = "0".repeat(64);
        assert!(matches!(
            connections.attach_ready(claim, &stale).await,
            Err(SandboxStoreError::Conflict)
        ));
        assert_eq!(self.native.effects.load(Ordering::SeqCst), 0);
        let startup = claim.startup.as_deref().expect("numbered startup claim");
        assert!(self
            .store
            .read_runtime_attachment(&authority.token, Some((startup, receipt)))
            .await
            .expect("read exact startup attachment after admitting the refresh")
            .is_some());
        connections
            .attach_ready(claim, receipt)
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "verified startup attachment failed after {} native context effects: {error:?}",
                    self.native.effects.load(Ordering::SeqCst)
                )
            });
        Ok(())
    }
}

async fn context_takeover(boundary: Boundary) {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let mut fixture = Fixture::with_segment_adoption(client.clone(), true).await;
    super::super::settings_replay_tests::install_mongo_worker(&mut fixture);
    let admitted = fixture.admit("retained-context-agent", None).await;
    fixture.run_startup(&admitted.id).await;
    let ready = fixture.stored(&admitted.id).await;
    let initial_refusal = matches!(
        boundary,
        Boundary::RetainedChoices | Boundary::RetainedChoicesAndReloadRefused
    );
    let reload_refused = matches!(boundary, Boundary::RetainedChoicesAndReloadRefused);
    if initial_refusal {
        let mut settings = ready.settings();
        settings.model = "saved-context-fixture-model".into();
        let result = fixture
            .database
            .collection::<mongodb::bson::Document>("agents")
            .update_one(
                mongodb::bson::doc! {"_id": ready.id.as_str()},
                mongodb::bson::doc! {
                    "$set": {"record.conversation.settings":
                        mongodb::bson::serialize_to_document(&settings).unwrap()},
                },
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
    }
    assert_eq!(ready.status, AgentStatus::Ready);
    let original = fixture.authority(&ready).await;
    let ready = prepare_context_log(&fixture, &ready, &original).await;
    let target = Harness::target(&ready);
    let native = Arc::new(NativeContext::default());
    let old_registry = fixture.harness.registry.clone();
    let pending = fence_context(
        &fixture.harness.store,
        &old_registry,
        &fixture.harness.updates,
        &original,
        &ready,
        boundary,
        &native,
    )
    .await;
    let operation = pending.conversation.operation.as_ref().unwrap();
    assert!(matches!(
        operation.intent,
        AgentOperationIntent::RefreshContext { revision: 1, .. }
    ));
    assert_eq!(operation.state, AgentOperationDelivery::DispatchFenced);
    let sequence = operation.sequence;
    assert_eq!(
        native.effects.load(Ordering::SeqCst),
        usize::from(matches!(boundary, Boundary::LostReceipt))
    );
    fixture.coordinator.begin_drain().await;
    fixture
        .coordinator
        .handoff(&original, async {
            old_registry.detach_owner(&original.token);
            Ok(())
        })
        .await
        .unwrap();

    let store = Arc::new(
        MongoSandboxStore::open(&client, fixture.database.name())
            .await
            .unwrap()
            .with_segment_adoption_enabled(true)
            .enable_agent_ownership(WRITER.into())
            .await
            .unwrap()
            .with_prepared_active_proof_for_test(&ready.id)
            .await,
    );
    let next = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: WRITER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://context-recovery.fixture".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let harness = &mut fixture.harness;
    harness.store = store.clone();
    harness.registry = Arc::new(LiveAgentRegistry::default());
    harness.registry.install_ownership(next.clone());
    harness.updates = DurableAgentUpdateRecorder::new(store.clone());
    let owner = next.acquire(&ready.id).await.unwrap().unwrap();
    let adapter = Arc::new(ContextReconnect {
        inner: harness.adapter.clone(),
        native: native.clone(),
        transient: matches!(boundary, Boundary::TransientReconnect),
        revoke_on_receipt: matches!(boundary, Boundary::StaleReceipt).then(|| owner.token.clone()),
        choice_restore: if initial_refusal {
            RetainedChoiceRestore::ModelAndEffortRefused
        } else {
            RetainedChoiceRestore::NotAttempted
        },
        reload_refused,
        store: store.clone(),
        registry: harness.registry.clone(),
        target: target.clone(),
        sequence,
    });
    let demand = Arc::new(OnDemandAttachments::new(Arc::default()));
    harness.worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter,
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: harness.updates.clone(),
            operations: AgentOperationService::new(store.clone(), harness.registry.clone()),
            registry: harness.registry.clone(),
        },
        AgentWorkerConfig::new(WRITER, DEPLOYMENT_ID)
            .with_ownership(Some(next.clone()))
            .with_lazy_idle_attachments(demand.clone()),
    );

    assert!(owner.token.epoch > original.token.epoch);
    assert!(original
        .run(AgentRuntimeRegistry::recover_missing_attachment(
            harness.registry.as_ref(),
            &AgentRuntimeTarget {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
            }
        ))
        .await
        .is_err());
    assert_eq!(harness.stored(&ready.id).await, pending);

    let probe = runtime_tests::RuntimeProbe::gated();
    let (router, worker) =
        conversation_router_with_probe(harness, Some(probe.clone()), WRITER).await;
    let router = authenticated(router, harness);
    let worker = worker.with_ownership(Some(next));
    let post = || {
        let mut request = Route::ResponsesV2.request(&ready.id, "Continue once after recovery");
        *request.uri_mut() = format!("/api/v2/agents/{}/responses", ready.id)
            .parse()
            .unwrap();
        request
            .headers_mut()
            .insert("prefer", "return=minimal".parse().unwrap());
        router.clone().oneshot(request)
    };
    let receipt = post().await.unwrap();
    assert_eq!(receipt.status(), StatusCode::NO_CONTENT);
    let id = AgentCommandId(
        receipt.headers()["x-cma-command-id"]
            .to_str()
            .unwrap()
            .into(),
    );
    let queued = store.get_command(&id).await.unwrap().unwrap();
    worker.run_scheduled(&id).await.unwrap();
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert_eq!(store.get_command(&id).await.unwrap(), Some(queued.clone()));
    assert!(!demand.is_requested(&ready.id));
    let buckets = [layer2_core::sandbox_shard_id(ready.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: WRITER,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let revision_before_attach = harness.stored(&ready.id).await.revision;
    let installed = harness
        .worker
        .scoped_connections(store.clone())
        .reconcile_in(&scope, SystemTime::now())
        .await;
    if initial_refusal {
        let (expected, revision) = if reload_refused {
            (
                Some(RetainedChoiceWarning::ModelAndEffort),
                revision_before_attach,
            )
        } else {
            (None, revision_before_attach + 1)
        };
        let current = harness.stored(&ready.id).await;
        assert_eq!(
            store.retained_choice_warning(&current).await.unwrap(),
            expected,
            "only the earlier refusal without a later application may remain visible"
        );
        let row = fixture
            .database
            .collection::<mongodb::bson::Document>("agents")
            .find_one(mongodb::bson::doc! {"_id": ready.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let observation = row.get_document("retained_choice_warning_v1").unwrap();
        assert_eq!(
            observation.get_i64("agent_revision").unwrap(),
            i64::try_from(revision).unwrap()
        );
        if reload_refused {
            assert_eq!(installed.unwrap(), 0);
            assert!(!harness.registry.target_is_attached(&target));
            assert_eq!(
                current.conversation.operation,
                pending.conversation.operation
            );
            assert_eq!(observation.get_str("warning").unwrap(), "model_and_effort");
            assert_eq!(native.effects.load(Ordering::SeqCst), 0);
            fixture.database.drop().await.unwrap();
            return;
        }
        assert_eq!(observation.get_str("warning").unwrap(), "applied");
    }
    if matches!(
        boundary,
        Boundary::TransientReconnect | Boundary::StaleReceipt
    ) {
        if matches!(boundary, Boundary::StaleReceipt) {
            assert!(matches!(
                installed,
                Ok(0) | Err(layer2_core::sandbox::store::SandboxStoreError::Conflict)
            ));
            assert_eq!(native.effects.load(Ordering::SeqCst), 1);
        } else {
            assert_eq!(installed.unwrap(), 0);
        }
        assert!(!harness.registry.target_is_attached(&target));
        assert_eq!(
            harness.stored(&ready.id).await.conversation.operation,
            pending.conversation.operation
        );
        assert_eq!(store.get_command(&id).await.unwrap(), Some(queued));
        fixture.database.drop().await.unwrap();
        return;
    }
    assert_eq!(
        installed.unwrap(),
        1,
        "a blocking refresh must be picked up without an attach request"
    );
    let recovered = harness.stored(&ready.id).await;
    assert!(harness.registry.target_is_attached(&target));
    assert_eq!(recovered.conversation.managed_guidance_revision, 1);
    let settled = recovered.conversation.operation.unwrap();
    assert_eq!(settled.sequence, sequence);
    assert_eq!(settled.state, AgentOperationDelivery::ExecutionObserved);
    assert_eq!(native.effects.load(Ordering::SeqCst), 1);
    let duplicate = post().await.unwrap();
    assert_eq!(duplicate.status(), StatusCode::NO_CONTENT);
    assert_eq!(duplicate.headers()["x-cma-command-id"], id.as_str());
    worker.run_scheduled(&id).await.unwrap();
    worker.run_scheduled(&id).await.unwrap();
    assert_eq!(probe.inputs().len(), 1);
    let dispatched = store.get_command(&id).await.unwrap().unwrap();
    assert_eq!(dispatched.receipt, queued.receipt);
    let turn = dispatched
        .work
        .dispatch
        .expect("the queued response started")
        .turn_sequence;
    let logs = store
        .agent_log(&ready.id, pending.conversation.last_seq, 64)
        .await
        .unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(&entry.kind,
                AgentLogKind::TurnStarted { turn_sequence, .. } if *turn_sequence == turn
            ))
            .count(),
        1
    );
    probe.release_reply();
    fixture.database.drop().await.unwrap();
}

async fn prepare_context_log(fixture: &Fixture, ready: &Agent, owner: &Arc<Authority>) -> Agent {
    let store = &fixture.harness.store;
    crate::store::skill_result_test_support::enable_segments(store, ready).await;
    owner
        .run(store.append_agent_log_keyed(
            &ready.id,
            &AgentLogPublicationIdentity {
                key: "retained-context-log-adoption".into(),
                fingerprint: [7; 32],
                appended_at: layer2_core::now_rfc3339(),
            },
            AgentLogKind::AvailableCommandsSet { commands: vec![] },
        ))
        .await
        .unwrap()
        .unwrap();
    crate::store::skill_result_test_support::assert_format(store, &ready.id, true).await;
    fixture.stored(&ready.id).await
}

async fn fence_context(
    store: &Arc<MongoSandboxStore>,
    registry: &Arc<LiveAgentRegistry>,
    updates: &Arc<DurableAgentUpdateRecorder>,
    owner: &Arc<Authority>,
    ready: &Agent,
    boundary: Boundary,
    native: &Arc<NativeContext>,
) -> Agent {
    let interrupted = Arc::new(Notify::new());
    let (_updates, receive) = mpsc::channel(4);
    owner
        .run(async {
            let witness = store
                .read_runtime_attachment(&owner.token, None)
                .await
                .unwrap()
                .unwrap();
            registry
                .attach_verified_runtime(
                    &witness,
                    original_writer(boundary, native.clone(), &interrupted),
                    receive,
                    updates.clone(),
                )
                .unwrap();
        })
        .await
        .unwrap();
    let operations = AgentOperationService::new(store.clone(), registry.clone());
    {
        let refresh = owner.run(operations.refresh_managed_context(&ready.id, 1, GUIDANCE, &[]));
        tokio::pin!(refresh);
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::select! {
                _ = interrupted.notified() => {}
                result = &mut refresh => panic!("refresh returned before the writer stopped: {result:?}"),
            }
        })
        .await
        .expect("refresh writer reached the committed fence");
    }
    let pending = store.get_agent(&ready.id).await.unwrap().unwrap();
    assert_eq!(
        pending.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::DispatchFenced
    );
    pending
}

#[derive(Default)]
struct NativeContext {
    applied: std::sync::Mutex<Option<u64>>,
    effects: AtomicUsize,
    prompts: AtomicUsize,
}

impl NativeContext {
    fn apply(&self, input: ConversationInput) {
        let ConversationInput::RefreshContext {
            operation_sequence,
            readiness_receipt,
            guidance,
            ..
        } = input
        else {
            panic!("context writer must replay the retained input")
        };
        assert_eq!(readiness_receipt, "a".repeat(64));
        assert_eq!(guidance, GUIDANCE);
        let mut applied = self.applied.lock().unwrap();
        if let Some(original) = *applied {
            assert_eq!(original, operation_sequence);
        } else {
            *applied = Some(operation_sequence);
            self.effects.fetch_add(1, Ordering::SeqCst);
        }
    }
}

struct ContextSupport;

#[async_trait::async_trait]
impl ConversationSettingsSupport for ContextSupport {
    async fn system_prompt_supported(&self) -> bool {
        false
    }
    async fn managed_context_receipt(&self, _sequence: u64) -> Option<String> {
        Some("a".repeat(64))
    }
}

fn original_writer(
    boundary: Boundary,
    native: Arc<NativeContext>,
    interrupted: &Arc<Notify>,
) -> ConversationInputSender {
    let interrupted = interrupted.clone();
    ConversationInputSender::spawn(1, move |input| {
        let interrupted = interrupted.clone();
        if matches!(boundary, Boundary::LostReceipt) {
            native.apply(input);
        }
        async move {
            interrupted.notify_one();
            std::future::pending().await
        }
    })
    .with_settings_support(Arc::new(ContextSupport))
}

struct ContextReconnect {
    inner: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    native: Arc<NativeContext>,
    transient: bool,
    revoke_on_receipt: Option<OwnershipToken>,
    choice_restore: RetainedChoiceRestore,
    reload_refused: bool,
    store: Arc<MongoSandboxStore>,
    registry: Arc<LiveAgentRegistry>,
    target: LiveAgentTarget,
    sequence: u64,
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for ContextReconnect {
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
    async fn resources(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        self.inner.resources(handle).await
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        fence: u64,
        request: &AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.inner
            .reconnect_agent(
                handle,
                fence,
                request,
                retained_settings,
                conversation,
                updates,
            )
            .await
    }
    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        fence: u64,
        request: &AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation: &str,
        sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        assert_eq!(sequence, self.sequence);
        if self.transient {
            return Err(AdapterError::Rejected("transient reconnect fixture".into()));
        }
        if self.choice_restore != RetainedChoiceRestore::NotAttempted {
            assert_eq!(
                retained_settings.model.as_deref(),
                Some("saved-context-fixture-model")
            );
        }
        let channel = self
            .inner
            .reconnect_agent(
                handle,
                fence,
                request,
                retained_settings,
                conversation,
                updates,
            )
            .await?;
        let (native, registry, target, store) = (
            self.native.clone(),
            self.registry.clone(),
            self.target.clone(),
            self.store.clone(),
        );
        let writer = channel.input.clone();
        let revoke = self.revoke_on_receipt.clone();
        let reload_refused = self.reload_refused;
        let input = ConversationInputSender::spawn(1, move |input| {
            let (native, registry, target, store, writer) = (
                native.clone(),
                registry.clone(),
                target.clone(),
                store.clone(),
                writer.clone(),
            );
            let revoke = revoke.clone();
            async move {
                if matches!(&input, ConversationInput::RefreshContext { .. }) {
                    assert!(!registry.target_is_attached(&target));
                    let current = store.get_agent(&target.agent_id).await.unwrap().unwrap();
                    let operation = current.conversation.operation.unwrap();
                    assert_eq!(operation.sequence, sequence);
                    assert!(operation.blocks_dispatch());
                    if reload_refused {
                        return Err(AdapterError::Rejected(
                            "model refused on context reload".into(),
                        ));
                    }
                    native.apply(input);
                    if let Some(owner) = revoke {
                        store
                            .agent_ownership
                            .as_ref()
                            .unwrap()
                            .release(&owner)
                            .await
                            .unwrap();
                    }
                    Ok(())
                } else {
                    if matches!(
                        input,
                        ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
                    ) {
                        native.prompts.fetch_add(1, Ordering::SeqCst);
                    }
                    writer.send(input).await
                }
            }
        })
        .with_fixture_restored_choices(self.choice_restore);
        Ok(layer3_adapter::ConversationChannel { input, ..channel })
    }
}
