use super::super::first_message_contention_tests::scoped_startup::Fixture;
use super::cross_interface_tests::{authenticated, Route};
use super::*;
use crate::sandbox::live_agents::OnDemandAttachments;
use crate::store::MongoSandboxStore;
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, OwnershipStore, OwnershipToken, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationIntent, AgentOperationKind};
use layer3_adapter::{AgentOpenRequest, ConversationSettingsSupport};
use mongodb::Client;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;
use tower::ServiceExt;

const WRITER: &str = "context-successor";
const GUIDANCE: &str = "Keep the test workspace unchanged.";

#[derive(Clone, Copy)]
enum Boundary {
    BeforeNativeWrite,
    LostReceipt,
    TransientReconnect,
    StaleReceipt,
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

async fn context_takeover(boundary: Boundary) {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let mut fixture = Fixture::new(client.clone()).await;
    super::super::settings_replay_tests::install_mongo_worker(&mut fixture);
    let admitted = fixture.admit("retained-context-agent", None).await;
    fixture.run_startup(&admitted.id).await;
    let ready = fixture.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let original = fixture.authority(&ready).await;
    let target = Harness::target(&ready);
    let native = Arc::new(NativeContext::default());
    let interrupted = Arc::new(Notify::new());
    let old_registry = fixture.harness.registry.clone();
    let old_input = original_writer(boundary, native.clone(), &interrupted);
    let (_updates, receive) = mpsc::channel(4);
    original
        .run(async {
            let witness = fixture
                .harness
                .store
                .read_runtime_attachment(&original.token, None)
                .await
                .unwrap()
                .unwrap();
            fixture
                .harness
                .registry
                .attach_verified_runtime(
                    &witness,
                    old_input,
                    receive,
                    fixture.harness.updates.clone(),
                )
                .unwrap();
        })
        .await
        .unwrap();
    let operations =
        AgentOperationService::new(fixture.harness.store.clone(), old_registry.clone());
    {
        let refresh = original.run(operations.refresh_managed_context(&ready.id, 1, GUIDANCE, &[]));
        tokio::pin!(refresh);
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::select! {
                _ = interrupted.notified() => {}
                result = &mut refresh => panic!("refresh returned before the Manager stopped: {result:?}"),
            }
        }).await.expect("refresh writer reached the committed fence");
    }
    let pending = fixture.stored(&ready.id).await;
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
    let installed = harness
        .worker
        .scoped_connections(store.clone())
        .reconcile_in(&scope, SystemTime::now())
        .await;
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

#[derive(Default)]
struct NativeContext {
    applied: std::sync::Mutex<Option<u64>>,
    effects: AtomicUsize,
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
    inner: Arc<dyn SandboxAdapter>,
    native: Arc<NativeContext>,
    transient: bool,
    revoke_on_receipt: Option<OwnershipToken>,
    store: Arc<MongoSandboxStore>,
    registry: Arc<LiveAgentRegistry>,
    target: LiveAgentTarget,
    sequence: u64,
}

#[async_trait::async_trait]
impl SandboxAdapter for ContextReconnect {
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
    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        fence: u64,
        request: &AgentOpenRequest,
        conversation: &str,
        sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        assert_eq!(sequence, self.sequence);
        if self.transient {
            return Err(AdapterError::Rejected("transient reconnect fixture".into()));
        }
        let channel = self
            .inner
            .reconnect_agent(handle, fence, request, conversation, updates)
            .await?;
        let (native, registry, target, store) = (
            self.native.clone(),
            self.registry.clone(),
            self.target.clone(),
            self.store.clone(),
        );
        let writer = channel.input.clone();
        let revoke = self.revoke_on_receipt.clone();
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
                    assert_eq!(
                        current.conversation.operation.unwrap().state,
                        AgentOperationDelivery::DispatchFenced
                    );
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
                    writer.send(input).await
                }
            }
        });
        Ok(layer3_adapter::ConversationChannel { input, ..channel })
    }
}
