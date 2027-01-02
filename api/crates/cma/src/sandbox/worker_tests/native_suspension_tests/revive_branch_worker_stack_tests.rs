//! Production tests on 2 MiB Tokio workers for the retained
//! Revive branches other than the ordinary success publication and the
//! expired-custody refusal. Each fixture is seeded on a large-stack fixture
//! thread that drives the setup runtime. The measured workers then run the
//! scheduler's sweep body, `SandboxWorker::run_due_in`, as the spawned
//! production sweep task does, for a fresh worker composed with the shipped
//! `RetainedSandboxEffects` and the update fixture's receiver custody. The
//! sweep claims the admitted Revive and runs the numbered dispatcher, the
//! fenced timeout guard, the Phase B effect and the Phase C or Phase R
//! publication inline.
//!
//! A provider interposer wraps the selectors' fixture provider. After the
//! provider applied a reopen batch it can hold the reply while the fixture
//! thread changes durable state, or lose the reply. Two branches cannot be
//! reached by a sweep: a duplicate receipt of an already published Revive,
//! and the selector's own mixed-slot batch receipt. Their shipped
//! `RetainedSandboxEffects` methods run as tasks of the measured workers.
//! Production tracing events inside each branch are the debugger-free
//! markers.
use super::{fixture_placement, wait_for_retry, MigrationRuntime, UpdateFixtureReceiver};
use crate::agent_manager::takeover::{
    CustodyRequest, MongoOperationGrant, ReceiverGrantStore, SandboxOperationAuthority,
};
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::scoped_sandbox_effects::{RetainedReceipt, RetainedSandboxEffects};
use crate::sandbox::worker::execution::SandboxOperationEffects;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, Outcome, PhaseBError, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch;
use crate::sandbox::worker::lifecycle::reopen_owned::{
    ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
};
use crate::sandbox::worker::{with_fixture_receiver_scope, SandboxReceiverCustody, SandboxWorker};
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::{
    retained_worker, RetainedRuntimeObservation,
};
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::sandbox::worker_tests::Harness;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandStore, AgentResponseStatus, CommandFailureCode,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentConversationStore, AgentLogStore, AgentMessageCheckpoint, AgentStore, SandboxEventStore,
    SandboxStore, SandboxStoreError, SandboxTransactionStore,
};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentUpdateOutcome, Sandbox, SandboxEventKind,
    SandboxStatus,
};
use layer2_core::AgentId;
use layer3_adapter::wire::v4::{
    AgentFault, AgentProcessPlan, AgentReopenOutcome, CredentialPlan, ReopenAgent, Reopened,
    RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
    RuntimeIdentity, StopAgentReceipt, StopAgentRequest, StopAgentResponse,
};
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationId, RuntimeAdoptionRequest, RuntimeCredential,
    RuntimeHandle, RuntimeOutputSource, RuntimeProvisionRequest, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter,
};
use mongodb::bson::{doc, Document};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::oneshot;

const FIXTURE_STACK: usize = 64 * 1024 * 1024;
const COMPLETED: &str = "Sandbox operation dispatch completed";
const DISPATCH: &str = "Sandbox operation dispatch";
const RESUMED: &str = "Revive confirmed the retained image and successor boot";
const SENT: &str = "sending retained reopen batch";
const UNACKNOWLEDGED: &str = "retained reopen batch acknowledgement unavailable or refused";
const PUBLISHED: &str = "Revive publication confirmed";
const FENCED: &str = "Rollback fence confirmed";
const ABSENT: &str = "Revive rollback confirmed provider compute absence";
const ROLLED_BACK: &str = "Revive rollback publication confirmed";
const RESOLVED: &str = "Rollback publication resolved";
const DEFERRED: &str = "image update follow-up deferred until admitted work settles";
const FOLLOWUP_FAILED: &str =
    "image update follow-up admission failed; the reconciler continues it";
/// Without an ownership coordinator the dispatcher renews custody on this
/// tick and stops at a stale renewal. A refusal that completes inside it was
/// returned by the shipped Phase C publication.
const RENEWAL_TICK: Duration = Duration::from_secs(2);

type Sites = Vec<(String, Site)>;
type PlacedReceipt = Result<Option<Result<RetainedReceipt, PhaseBError>>, SandboxStoreError>;

/// Run `step`'s future on a large fixture thread that drives the setup
/// runtime. Fixture futures need not be `Send` and never run on a measured
/// worker or on the libtest thread.
fn on_fixture_thread<T, F>(setup: &tokio::runtime::Runtime, step: impl FnOnce() -> F + Send) -> T
where
    T: Send,
    F: Future<Output = T>,
{
    let handle = setup.handle().clone();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("worker-stack-fixture-thread".into())
            .stack_size(FIXTURE_STACK)
            .spawn_scoped(scope, move || handle.block_on(step()))
            .unwrap()
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Run the production `entry` on the measured workers while `hook` runs on a
/// fixture thread, for a change made while the receiver holds its reply.
fn alongside<T, W, F>(
    setup: &tokio::runtime::Runtime,
    workers: &Workers,
    what: &'static str,
    entry: BoxFuture<'static, T>,
    hook: impl FnOnce() -> F + Send,
) -> ((T, (String, Site)), W)
where
    T: Send + 'static,
    W: Send,
    F: Future<Output = W>,
{
    let handle = setup.handle().clone();
    std::thread::scope(|scope| {
        let side = std::thread::Builder::new()
            .name("worker-stack-fixture-hook".into())
            .stack_size(FIXTURE_STACK)
            .spawn_scoped(scope, move || handle.block_on(hook()))
            .unwrap();
        let entered = on_workers(workers, what, entry);
        let changed = side
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (entered, changed)
    })
}

/// The selectors' fixture provider behind a reply interposer. Every call is
/// forwarded. After the provider applied a reopen batch, its reply can be
/// held until the fixture releases it, or lost; a faulted slot reports the
/// mixed-slot selector's unavailable conversation.
struct Interposer {
    inner: Arc<dyn SandboxAdapter>,
    faulted: Option<AgentId>,
    lose_next: AtomicBool,
    stale_generation: AtomicBool,
    held: Mutex<Option<Hold>>,
    reopen_attempts: AtomicUsize,
    delivered: AtomicUsize,
    lost: AtomicUsize,
    removed_agent: Option<AgentId>,
    stops: Mutex<Vec<StopAgentRequest>>,
}

struct Hold {
    reached: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
}

/// The fixture end of a held reply.
struct HeldReply {
    reached: oneshot::Receiver<()>,
    release: oneshot::Sender<()>,
}

impl Interposer {
    fn new(inner: Arc<dyn SandboxAdapter>, faulted: Option<AgentId>) -> Self {
        Self {
            inner,
            faulted,
            lose_next: AtomicBool::new(false),
            stale_generation: AtomicBool::new(false),
            held: Mutex::new(None),
            reopen_attempts: AtomicUsize::new(0),
            delivered: AtomicUsize::new(0),
            lost: AtomicUsize::new(0),
            removed_agent: None,
            stops: Mutex::new(Vec::new()),
        }
    }

    fn hold_next_reply(&self) -> HeldReply {
        let (reached, reached_by_fixture) = oneshot::channel();
        let (released_by_fixture, release) = oneshot::channel();
        *self.held.lock().unwrap() = Some(Hold { reached, release });
        HeldReply {
            reached: reached_by_fixture,
            release: released_by_fixture,
        }
    }

    fn lose_next_reply(&self) {
        self.lose_next.store(true, Ordering::SeqCst);
    }

    /// Delivered and lost batch replies.
    fn replies(&self) -> (usize, usize) {
        (
            self.delivered.load(Ordering::SeqCst),
            self.lost.load(Ordering::SeqCst),
        )
    }

    fn reply(
        &self,
        request: &RestoreAndReopenBatchRequest,
        applied: RestoreAndReopenBatchResponse,
    ) -> RestoreAndReopenBatchResponse {
        let Some(faulted) = &self.faulted else {
            return applied;
        };
        let agents = request
            .request
            .agents
            .iter()
            .map(|slot| {
                if slot.agent_id.as_str() == faulted.as_str() {
                    AgentReopenOutcome::AgentFault(AgentFault {
                        agent_id: slot.agent_id.clone(),
                        code: "conversation_unavailable".into(),
                        detail: "recorded fixture conversation cannot be opened".into(),
                    })
                } else {
                    AgentReopenOutcome::Reopened(Reopened {
                        agent_id: slot.agent_id.clone(),
                        conversation_id: slot.conversation_id.clone(),
                    })
                }
            })
            .collect();
        RestoreAndReopenBatchResponse::new(
            request.authority_fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                agents,
            },
        )
    }
}

impl HeldReply {
    /// Wait until the receiver holds its applied reply, make `change`, then
    /// release the reply to the shipped effect.
    async fn change<T>(self, change: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(30), self.reached)
            .await
            .expect("the sweep must reach the held batch reply")
            .expect("the interposer must hold the batch reply");
        let changed = change.await;
        self.release
            .send(())
            .expect("the shipped effect must still await its batch reply");
        changed
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for Interposer {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        self.inner.capabilities()
    }

    fn retained_startup_policy(&self) -> Option<&dyn layer3_adapter::RetainedStartupPolicyControl> {
        self.inner.retained_startup_policy()
    }

    async fn provision(
        &self,
        spec: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(spec).await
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

    async fn teardown_retained_runtime(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<()> {
        self.inner.teardown_retained_runtime(handle).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &layer3_adapter::AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        conversation_id: &str,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.inner
            .reconnect_agent(
                handle,
                authority_fence,
                request,
                retained_settings,
                conversation_id,
                updates,
            )
            .await
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> layer3_adapter::Result<RuntimeTransitionPermit> {
        self.inner
            .prepare_runtime_transition(request, operation_id, action)
            .await
    }

    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.inner
            .suspend_runtime_with_permit(request, permit)
            .await
    }

    async fn resume_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner
            .resume_runtime_with_permit(request, next, permit)
            .await
    }

    async fn verify_suspended_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<()> {
        self.inner.verify_suspended_runtime(request).await
    }

    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.inner.fence_runtime_transition(request, permit).await
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeStatus> {
        if self.stale_generation.load(Ordering::SeqCst) {
            return Err(AdapterError::Rejected("fixture stale generation".into()));
        }
        self.inner.runtime_status(handle).await
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        let inspected = self.inner.inspect_runtime(request).await?;
        if inspected.as_ref().is_some_and(|current| {
            current.observation.generation == request.generation
                && current.observation.handle == request.handle
        }) {
            self.stale_generation.store(false, Ordering::SeqCst);
        }
        Ok(inspected)
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &StopAgentRequest,
    ) -> layer3_adapter::Result<StopAgentResponse> {
        let Some(removed) = &self.removed_agent else {
            return self.inner.stop_agent(handle, request).await;
        };
        assert_eq!(request.request.slot.as_str(), removed.as_str());
        let mut stops = self.stops.lock().unwrap();
        stops.push(request.clone());
        if stops.len() == 1 {
            return Err(AdapterError::Unavailable(
                "fixture lost the applied Stop reply".into(),
            ));
        }
        assert_eq!(
            stops.first(),
            Some(request),
            "replay must use one exact Stop"
        );
        Ok(StopAgentResponse::new(
            request.authority_fence,
            StopAgentReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                slot: request.request.slot.clone(),
                live_processes: 0,
            },
        ))
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<RestoreAndReopenBatchResponse> {
        self.reopen_attempts.fetch_add(1, Ordering::SeqCst);
        if let Some(removed) = &self.removed_agent {
            if self.stops.lock().unwrap().len() < 2 {
                return Err(AdapterError::Unavailable(
                    "retained_tombstone_writer_unconfirmed".into(),
                ));
            }
            assert!(!request
                .request
                .agents
                .iter()
                .any(|agent| agent.agent_id.as_str() == removed.as_str()));
        }
        let applied = self.inner.restore_and_reopen_batch(handle, request).await?;
        if self.lose_next.swap(false, Ordering::SeqCst) {
            self.lost.fetch_add(1, Ordering::SeqCst);
            return Err(AdapterError::Unavailable(
                "fixture lost the applied Revive batch reply".into(),
            ));
        }
        let reply = self.reply(request, applied);
        let held = self.held.lock().unwrap().take();
        if let Some(Hold { reached, release }) = held {
            let _ = reached.send(());
            let _ = release.await;
        }
        self.delivered.fetch_add(1, Ordering::SeqCst);
        Ok(reply)
    }
}

async fn retained_effects(
    worker: &Arc<SandboxWorker>,
    store: &Arc<MongoSandboxStore>,
    custody: &Arc<MongoSandboxCredentialStore>,
    adapter: Arc<Interposer>,
) -> RetainedSandboxEffects {
    let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
        .await
        .credentials;
    RetainedSandboxEffects {
        worker: Arc::downgrade(worker),
        store: store.clone(),
        managed_credentials: None,
        credential_store: custody.clone(),
        image_update: NativeImageUpdate::new(
            store.clone(),
            adapter,
            Arc::new(NoopFundingAdapter),
            credentials,
            custody.clone(),
            "test".into(),
        ),
    }
}

/// A fresh Sandbox worker with the shipped retained effects and receiver
/// custody registered, as the Agent Manager installs them before its
/// scheduler starts. A second instance of the same effects serves the
/// branches a sweep cannot reach.
async fn production_worker(
    store: &Arc<MongoSandboxStore>,
    custody: &Arc<MongoSandboxCredentialStore>,
    adapter: &Arc<Interposer>,
) -> (Arc<SandboxWorker>, Arc<RetainedSandboxEffects>) {
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = retained_effects(&worker, store, custody, adapter.clone()).await;
    worker
        .install_scoped_operations(
            store.clone(),
            UpdateFixtureReceiver(store.as_ref().clone()),
            effects,
        )
        .unwrap();
    let direct = retained_effects(&worker, store, custody, adapter.clone()).await;
    (worker, Arc::new(direct))
}

/// One scheduler sweep, built here and polled by the measured task as the
/// spawned production sweep polls `run_due_in`.
fn sweep(
    worker: &Arc<SandboxWorker>,
    claim: &OperationContext,
) -> BoxFuture<'static, Result<usize, SandboxStoreError>> {
    let (worker, claim) = (worker.clone(), claim.clone());
    Box::pin(async move {
        let routing = fixture_placement(&claim);
        worker.run_due_in(SystemTime::now(), &routing).await
    })
}

/// The shipped Phase B effect inside the receiver scope that
/// `SandboxDispatchAuthority::run` places it in.
fn placed_phase_b(
    effects: &Arc<RetainedSandboxEffects>,
    store: &Arc<MongoSandboxStore>,
    claim: &OperationContext,
) -> BoxFuture<'static, PlacedReceipt> {
    let (effects, store, claim) = (effects.clone(), store.clone(), claim.clone());
    Box::pin(async move {
        let custody: Arc<dyn SandboxReceiverCustody> =
            Arc::new(UpdateFixtureReceiver(store.as_ref().clone()));
        let routing = fixture_placement(&claim);
        with_fixture_receiver_scope(
            store,
            &claim,
            routing,
            custody,
            None,
            effects.revive(&claim),
        )
        .await
    })
}

/// The shipped Phase C publication, which the timeout guard calls outside
/// the receiver scope.
fn phase_c(
    effects: &Arc<RetainedSandboxEffects>,
    claim: &OperationContext,
    receipt: RetainedReceipt,
) -> BoxFuture<'static, Result<Confirmed<()>, SandboxStoreError>> {
    let (effects, claim) = (effects.clone(), claim.clone());
    Box::pin(async move { effects.commit_phase_c(&claim, receipt).await })
}

/// The live-lease selectors' Revive. Op 8 publishes the target image and
/// Pause suspends it, both as fixture setup through `MigrationRuntime`. The
/// updated image is then admitted for Revive, with one wake command bound to
/// it when `command` is set.
struct Revival {
    client: mongodb::Client,
    db: String,
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    runtime: MigrationRuntime,
    reviving: Sandbox,
    agent: Agent,
    command: Option<AdmittedAgentCommand>,
    revive: OperationContext,
    /// Provider mutations before the measured Revive.
    before: (usize, usize, usize, usize),
}

/// The state a refused publication must leave untouched.
#[derive(Debug, PartialEq)]
struct Snapshot {
    sandbox: Sandbox,
    agent: Agent,
    log: Vec<AgentLogEntry>,
    command: Option<AdmittedAgentCommand>,
    cursor: Option<AgentMessageCheckpoint>,
}

impl Revival {
    async fn admit(command: bool) -> Self {
        Self::admit_with_removal(command, None).await.0
    }

    async fn admit_with_removal(
        command: bool,
        remove_workspace: Option<bool>,
    ) -> (Self, Option<Agent>) {
        let (client, db, store) = database().await;
        let store = Arc::new(store);
        let (sandbox, update) = store
            .seed_worker_image_update_fixture(super::super::TARGET, false, "fixture-member")
            .await;
        let (rotating, _) = store
            .read_image_update_target(&update)
            .await
            .unwrap()
            .unwrap();
        let parked = store
            .seed_parked_image_update_agent(&rotating, &update)
            .await;
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
        store.seed_image_update_custody(&sandbox, &custody).await;
        let runtime =
            MigrationRuntime::new(store.clone(), custody.clone(), &sandbox, &parked).await;
        runtime.accept_batch_reply();
        assert_eq!(runtime.update(&update).await, Outcome::Published);
        let active = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        let (paused, pause) = runtime.pause(&active).await;
        let removed = match remove_workspace {
            Some(workspace) => Some(
                store
                    .remove_agent_from_paused_reopen_fixture(&paused, workspace)
                    .await,
            ),
            None => None,
        };
        let paused = if removed.is_some() {
            store.get_sandbox(&paused.id).await.unwrap().unwrap()
        } else {
            paused
        };
        let revive = store
            .admit_updated_sandbox_revive_fixture(
                &paused,
                &pause.lease.owner_member,
                pause.owner_epoch,
            )
            .await;
        assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(revive.lease.phase, OpExecPhase::Executing);
        let reviving = store.get_sandbox(&paused.id).await.unwrap().unwrap();
        assert_eq!(reviving.status, SandboxStatus::Reviving);
        let paused_agent = store.get_agent(&parked.id).await.unwrap().unwrap();
        assert_eq!(paused_agent.status, AgentStatus::Paused);
        let command = if command {
            Some(
                store
                    .reserve_retained_reopen_fixture_command(&reviving, &paused_agent)
                    .await,
            )
        } else {
            None
        };
        let agent = store.get_agent(&parked.id).await.unwrap().unwrap();
        let before = runtime.mutations();
        eprintln!(
            "worker-stack revive admitted sandbox={} operation={} fence={} generation={}",
            reviving.id, revive.lease.op_id, revive.lease.op_fence, revive.runtime_generation
        );
        (
            Self {
                client,
                db,
                store,
                custody,
                runtime,
                reviving,
                agent,
                command,
                revive,
                before,
            },
            removed,
        )
    }

    async fn snapshot(&self) -> Snapshot {
        let store = &self.store;
        let id = &self.agent.id;
        let command = match &self.command {
            Some(command) => store
                .get_command(&command.receipt.envelope.command_id)
                .await
                .unwrap(),
            None => None,
        };
        Snapshot {
            sandbox: store.get_sandbox(&self.reviving.id).await.unwrap().unwrap(),
            agent: store.get_agent(id).await.unwrap().unwrap(),
            log: store.agent_log(id, 0, 100).await.unwrap(),
            command,
            cursor: store.agent_message_checkpoint(id).await.unwrap(),
        }
    }

    fn sandboxes(&self) -> mongodb::Collection<Document> {
        self.client.database(&self.db).collection("sandboxes")
    }

    fn commands(&self) -> mongodb::Collection<Document> {
        self.client.database(&self.db).collection("agent_commands")
    }

    async fn row(&self) -> Document {
        self.sandboxes()
            .find_one(doc! {"_id": self.reviving.id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn status(&self) -> SandboxStatus {
        let current = self.store.get_sandbox(&self.reviving.id).await.unwrap();
        current.unwrap().status
    }

    async fn revived_events(&self) -> usize {
        self.store
            .sandbox_events(&self.reviving.id, 0, 200)
            .await
            .unwrap()
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::Revived))
            .count()
    }

    /// Record the exact Resume permit before any launch, as the timeout
    /// selector does, so rollback fences the recorded transition.
    async fn reserve_resume_permit(&self) -> RuntimeTransitionPermit {
        let binding = self.reviving.retained_runtime_binding().unwrap();
        let source = retained_runtime_request(&self.reviving, binding, "test").unwrap();
        let key = self.revive.keys().supervisor_operation_key("revive.resume");
        let permit = self
            .runtime
            .adapter
            .prepare_runtime_transition(&source, key.as_str(), RuntimeTransitionAction::Resume)
            .await
            .unwrap();
        assert_eq!(
            self.store
                .retained_transition_permit(&self.revive, &self.reviving, Some(&permit))
                .await
                .unwrap(),
            Confirmed::Applied(Some(permit.clone()))
        );
        permit
    }

    /// Move the admitted deadline into the past, as the timeout selector does.
    async fn expire_deadline(&self) {
        let now_ms = self
            .store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let expired = self
            .sandboxes()
            .update_one(
                doc! {"_id": self.reviving.id.as_str(), "op_lease.op_id": &self.revive.lease.op_id},
                doc! {"$set": {"op_lease.deadline_at_ms": now_ms - 1}},
            )
            .await
            .unwrap();
        assert_eq!(expired.modified_count, 1);
    }

    /// Provider mutations since the Revive was admitted: Suspends, target
    /// launches, batch attempts and batch executions.
    fn provider(&self) -> (usize, usize, usize, usize) {
        let now = self.runtime.mutations();
        (
            now.0 - self.before.0,
            now.1 - self.before.1,
            now.2 - self.before.2,
            now.3 - self.before.3,
        )
    }

    async fn remove(self) {
        self.client.database(&self.db).drop().await.unwrap();
    }
}

/// The dispatcher completed the claimed Revive with `outcome`.
fn completed(capture: &Capture, what: &str, outcome: &str) -> Sites {
    capture.sites(
        what,
        COMPLETED,
        &[("operation", "ReviveSandbox"), ("outcome", outcome)],
    )
}

/// The shipped Phase B: the successor boot was confirmed and the batch was
/// sent under confirmed receiver custody.
fn dispatched(capture: &Capture, what: &str) -> Sites {
    let mut sites = capture.sites(what, RESUMED, &[]);
    sites.extend(capture.sites(
        what,
        DISPATCH,
        &[("event", "custody_confirmed"), ("kind", "ReviveSandbox")],
    ));
    sites.extend(capture.sites(what, SENT, &[]));
    sites
}

/// A refused Phase C: one completion with a refused outcome, and neither a
/// terminal publication nor a rollback.
fn refused(capture: &Capture, what: &str, outcomes: &[&str]) -> Sites {
    let mut sites = Vec::new();
    for &outcome in outcomes {
        let pairs = [("operation", "ReviveSandbox"), ("outcome", outcome)];
        for marker in capture.matching(COMPLETED, &pairs) {
            eprintln!("worker-stack marker {what}: {marker:?}");
            sites.push((format!("{what}: {COMPLETED} {outcome}"), marker.site));
        }
    }
    assert_eq!(sites.len(), 1, "{what}: one refused Revive completion");
    assert!(capture.matching(PUBLISHED, &[]).is_empty(), "{what}");
    let terminal = [("event", "terminal_applied")];
    assert!(capture.matching(DISPATCH, &terminal).is_empty(), "{what}");
    assert!(capture.matching(FENCED, &[]).is_empty(), "{what}");
    sites
}

/// The ordinary Phase C publication inside the sweep.
fn published(capture: &Capture, what: &str, count: usize) -> Sites {
    let mut sites = completed(capture, what, "Some(Published)");
    sites.extend(capture.sites(what, PUBLISHED, &[]));
    sites.extend(capture.sites(
        what,
        DISPATCH,
        &[("event", "terminal_applied"), ("kind", "ReviveSandbox")],
    ));
    assert_eq!(capture.matching(PUBLISHED, &[]).len(), count, "{what}");
    sites
}

/// R1, the rollback proof and the Phase R publication inside the sweep.
fn rolled_back(capture: &Capture, what: &str, cause: &str) -> Sites {
    let mut sites = capture.sites(what, FENCED, &[("cause", cause)]);
    sites.extend(capture.sites(what, ABSENT, &[]));
    sites.extend(capture.sites(what, ROLLED_BACK, &[("cause", cause)]));
    sites.extend(capture.sites(what, RESOLVED, &[("terminal", "RolledBack")]));
    sites.extend(completed(capture, what, "Some(RolledBack)"));
    sites
}

/// Successive scheduler sweeps on the measured workers until the Revive
/// leaves Reviving. A claim that installs R1 itself may yield before the
/// next sweep runs the rollback.
fn sweep_until_settled(
    setup: &tokio::runtime::Runtime,
    workers: &Workers,
    what: &'static str,
    revival: &Revival,
    worker: &Arc<SandboxWorker>,
) -> Sites {
    let mut entries = Vec::new();
    for _ in 0..3 {
        let (swept, entry) = on_workers(workers, what, sweep(worker, &revival.revive));
        let completed = swept.unwrap();
        eprintln!("worker-stack {what} sweep completed={completed}");
        entries.push(entry);
        if on_fixture_thread(setup, || revival.status()) != SandboxStatus::Reviving {
            return entries;
        }
    }
    panic!("{what}: the Revive did not leave Reviving within three sweeps");
}

/// The parent is admitted for retirement while the receiver holds the
/// applied batch reply. The sweep's Phase C publication refuses the changed
/// parent and leaves the parent, Agent, history and command unchanged.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_publication_refuses_a_changed_parent_on_two_mib_workers() {
    const WHAT: &str = "revive-changed-parent";
    record_environment(WHAT);
    let setup = setup_runtime();
    let (revival, retiring) = on_fixture_thread(&setup, || async {
        let revival = Revival::admit(true).await;
        let retiring = revival
            .store
            .as_ref()
            .clone()
            .enable_agent_ownership("fixture-retirement".into())
            .await
            .unwrap();
        (revival, retiring)
    });
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let held = adapter.hold_next_reply();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let started = std::time::Instant::now();
    let ((swept, entry), changed) = alongside(
        &setup,
        &workers,
        WHAT,
        sweep(&worker, &revival.revive),
        || {
            held.change(async {
                let current = retiring
                    .get_sandbox(&revival.reviving.id)
                    .await
                    .unwrap()
                    .unwrap();
                let retired = retiring
                    .admit_operator_retirement(&current, &layer2_core::now_rfc3339())
                    .await
                    .unwrap();
                assert_eq!(retired.status, SandboxStatus::Retiring);
                assert!(retired.revision > current.revision);
                revival.snapshot().await
            })
        },
    );
    let elapsed = started.elapsed();
    eprintln!("worker-stack {WHAT} elapsed={elapsed:?}");
    assert_eq!(swept.unwrap(), 0, "a refused publication completes no work");
    assert!(elapsed < RENEWAL_TICK, "{WHAT}: {elapsed:?}");
    assert_eq!(adapter.replies(), (1, 0));
    let mut sites = vec![entry];
    sites.extend(dispatched(&capture, WHAT));
    sites.extend(refused(
        &capture,
        WHAT,
        &["Some(StaleFence)", "Some(Superseded)"],
    ));
    let after = on_fixture_thread(&setup, || revival.snapshot());
    assert_eq!(after.sandbox.status, SandboxStatus::Retiring);
    assert_eq!(after, changed);
    assert_eq!(revival.provider().3, 1, "exactly one provider batch");
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_after_offline_workspace_removal_replays_lost_stop() {
    revive_after_offline_removal_replays_lost_stop(true);
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_after_offline_agent_delete_replays_lost_stop() {
    revive_after_offline_removal_replays_lost_stop(false);
}

fn revive_after_offline_removal_replays_lost_stop(remove_workspace: bool) {
    let setup = setup_runtime();
    let (revival, removed) = on_fixture_thread(&setup, || {
        Revival::admit_with_removal(false, Some(remove_workspace))
    });
    let removed = removed.unwrap();
    let mut adapter = Interposer::new(revival.runtime.adapter.clone(), None);
    adapter.removed_agent = Some(removed.id.clone());
    let adapter = Arc::new(adapter);
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let workers = Workers::new(TWO_MIB);
    let (applied, _) = on_workers(
        &workers,
        "removed-agent-stop",
        sweep(&worker, &revival.revive),
    );
    assert_eq!(applied.unwrap(), 1);
    let (dispatch, retry) = on_fixture_thread(&setup, || async {
        let row = revival.row().await;
        assert_eq!(row.get_str("status").unwrap(), "reviving");
        assert!(!row.contains_key("op_revive_receipt_sha256"));
        let dispatch = row.get_document("op_revive_dispatch").unwrap().clone();
        let count = if remove_workspace { 3 } else { 2 };
        assert_eq!(dispatch.get_array("tombstones").unwrap().len(), count);
        assert_eq!(
            row.get_array("pending_dir_tombstones").unwrap().len(),
            count
        );
        let retry = wait_for_retry(&revival.store, &revival.revive).await;
        (dispatch, retry)
    });
    let first = {
        let stops = adapter.stops.lock().unwrap();
        let [stop] = stops.as_slice() else {
            panic!("the first sweep must attempt the removed Agent's Stop before reopen");
        };
        assert_eq!(stop.authority_fence, removed.operation_fence());
        let provenance = stop.provenance.as_ref().unwrap();
        assert_eq!(provenance.originating_fence, removed.operation_fence());
        assert_eq!(
            provenance.workspace_id.as_deref(),
            Some(removed.workspace_id.as_str())
        );
        assert_eq!(
            provenance.runtime.boot_id,
            dispatch.get_str("boot_id").unwrap()
        );
        stop.clone()
    };
    assert_eq!(adapter.reopen_attempts.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.replies(), (0, 0));

    let (applied, _) = on_workers(&workers, "removed-agent-replay", sweep(&worker, &retry));
    assert_eq!(applied.unwrap(), 1);
    assert_eq!(
        adapter.stops.lock().unwrap().as_slice(),
        &[first.clone(), first]
    );
    assert_eq!(adapter.reopen_attempts.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.replies(), (1, 0));
    on_fixture_thread(&setup, || async {
        let row = revival.row().await;
        assert_eq!(row.get_str("status").unwrap(), "active");
        assert_eq!(row.get_document("op_revive_dispatch").unwrap(), &dispatch);
        assert!(row
            .get_array("pending_dir_tombstones")
            .map_or(true, Vec::is_empty));
        assert!(row.get_str("op_revive_receipt_sha256").is_ok());
        assert_eq!(
            revival.store.get_agent(&removed.id).await.unwrap(),
            Some(removed)
        );
        let sibling = revival
            .store
            .get_agent(&revival.agent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sibling.status, AgentStatus::Ready);
        assert_eq!(
            sibling.conversation.conversation_id,
            revival.agent.conversation.conversation_id
        );
        revival.remove().await;
    });
}

/// A second wake command is admitted against the same Revive while
/// the receiver holds the applied batch reply. The sweep's Phase C still
/// publishes and settles the late command without losing it.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_publication_keeps_a_concurrent_message_on_two_mib_workers() {
    const WHAT: &str = "revive-concurrent-message";
    record_environment(WHAT);
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || Revival::admit(false));
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let held = adapter.hold_next_reply();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let ((swept, entry), late) = alongside(
        &setup,
        &workers,
        WHAT,
        sweep(&worker, &revival.revive),
        || {
            held.change(async {
                let store = &revival.store;
                let parent = store
                    .get_sandbox(&revival.reviving.id)
                    .await
                    .unwrap()
                    .unwrap();
                let agent = store.get_agent(&revival.agent.id).await.unwrap().unwrap();
                let late = store
                    .reserve_retained_reopen_fixture_command(&parent, &agent)
                    .await;
                let row = revival
                    .commands()
                    .find_one(doc! {"_id": late.receipt.envelope.command_id.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(row.get_str("status").unwrap(), "admitted");
                let binding = row.get_document("revive_operation").unwrap();
                assert_eq!(
                    binding.get_str("op_id").unwrap(),
                    revival.revive.lease.op_id
                );
                late
            })
        },
    );
    assert_eq!(swept.unwrap(), 1);
    assert_eq!(adapter.replies(), (1, 0));
    let mut sites = vec![entry];
    sites.extend(dispatched(&capture, WHAT));
    sites.extend(published(&capture, WHAT, 1));
    let (active, settled) = on_fixture_thread(&setup, || async {
        let id = &late.receipt.envelope.command_id;
        let settled = revival.store.get_command(id).await.unwrap().unwrap();
        (revival.snapshot().await, settled)
    });
    assert_eq!(active.sandbox.status, SandboxStatus::Active);
    assert_eq!(active.agent.status, AgentStatus::Ready);
    assert!(active.command.is_none());
    assert_eq!(settled.receipt, late.receipt);
    assert_eq!(settled.queue_deadline, late.queue_deadline);
    assert_eq!(settled.work, late.work);
    assert_eq!(settled.revision, late.revision + 1);
    assert_eq!(settled.status, AgentResponseStatus::Queued);
    assert_eq!(revival.provider().3, 1, "exactly one provider batch");
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

/// Another member takes the Revive over while the receiver holds the
/// applied batch reply. The old owner's Phase C publication is a stale
/// fence, and the replacement lease, history and command are preserved.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_publication_refuses_a_replaced_owner_on_two_mib_workers() {
    const WHAT: &str = "revive-replaced-owner";
    record_environment(WHAT);
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || Revival::admit(true));
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let held = adapter.hold_next_reply();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let started = std::time::Instant::now();
    let ((swept, entry), (successor, changed)) = alongside(
        &setup,
        &workers,
        WHAT,
        sweep(&worker, &revival.revive),
        || {
            held.change(async {
                let lease = &revival.revive.lease;
                let current = revival
                    .store
                    .get_sandbox(&revival.reviving.id)
                    .await
                    .unwrap()
                    .unwrap();
                let successor = revival
                    .store
                    .replace_reopen_fixture_owner(&current, lease)
                    .await;
                assert!(successor.op_fence > lease.op_fence);
                assert_eq!(successor.op_id, lease.op_id);
                assert_eq!(successor.deadline_at_ms, lease.deadline_at_ms);
                (successor, revival.snapshot().await)
            })
        },
    );
    let elapsed = started.elapsed();
    eprintln!("worker-stack {WHAT} elapsed={elapsed:?}");
    assert_eq!(swept.unwrap(), 0, "a stale publication completes no work");
    assert!(elapsed < RENEWAL_TICK, "{WHAT}: {elapsed:?}");
    assert_eq!(adapter.replies(), (1, 0));
    let mut sites = vec![entry];
    sites.extend(dispatched(&capture, WHAT));
    sites.extend(refused(&capture, WHAT, &["Some(StaleFence)"]));
    let (after, row) = on_fixture_thread(&setup, || async {
        (revival.snapshot().await, revival.row().await)
    });
    assert_eq!(after, changed);
    assert_eq!(after.sandbox.status, SandboxStatus::Reviving);
    assert_eq!(after.agent, revival.agent);
    assert_eq!(after.command, revival.command);
    assert_eq!(row.get_i64("owner_epoch").unwrap(), 2);
    assert_eq!(
        row.get_document("op_lease").unwrap(),
        &mongodb::bson::serialize_to_document(&successor).unwrap()
    );
    assert_eq!(revival.provider().3, 1, "exactly one provider batch");
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

/// The provider applies the batch and its reply is lost. The
/// sweep schedules a retry without moving custody, participants or output.
/// The retried claim's Phase B replays the recorded batch as a duplicate
/// receipt, the next sweep publishes once, and the duplicate receipt then
/// replays that publication.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_replays_a_lost_batch_reply_once_on_two_mib_workers() {
    const WHAT: &str = "revive-lost-reply";
    record_environment(WHAT);
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || Revival::admit(true));
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, effects) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let (before, revived_before) = on_fixture_thread(&setup, || async {
        (revival.snapshot().await, revival.revived_events().await)
    });
    adapter.lose_next_reply();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);

    let (lost, lost_entry) = on_workers(&workers, WHAT, sweep(&worker, &revival.revive));
    assert_eq!(lost.unwrap(), 1, "the lost reply schedules a retry");
    assert_eq!(adapter.replies(), (0, 1));
    let mut sites = vec![lost_entry];
    sites.extend(dispatched(&capture, WHAT));
    sites.extend(capture.sites(WHAT, UNACKNOWLEDGED, &[]));
    sites.extend(completed(&capture, WHAT, "Some(RetryScheduled)"));
    assert!(capture.matching(PUBLISHED, &[]).is_empty());
    let (unmoved, retry) = on_fixture_thread(&setup, || async {
        let unmoved = revival.snapshot().await;
        (
            unmoved,
            wait_for_retry(&revival.store, &revival.revive).await,
        )
    });
    assert_eq!(unmoved.sandbox.status, SandboxStatus::Reviving);
    assert!(unmoved.sandbox.runtime.is_none());
    assert_eq!(
        unmoved.sandbox.lifecycle.home,
        revival.reviving.lifecycle.home
    );
    assert_eq!(unmoved.agent, before.agent);
    assert_eq!(unmoved.log, before.log);
    assert_eq!(unmoved.command, before.command);
    assert_eq!(unmoved.cursor, before.cursor);
    assert_eq!(retry.keys(), revival.revive.keys());
    assert_eq!(
        revival.provider().3,
        1,
        "the provider applied the batch once"
    );

    // A different member may still cache the paused predecessor under this handle.
    adapter.stale_generation.store(true, Ordering::SeqCst);
    // Deviation: no sweep can hold a second receipt for one claim, so the
    // shipped Phase B runs directly in the receiver scope on the workers.
    let (duplicate, duplicate_entry) = on_workers(
        &workers,
        WHAT,
        placed_phase_b(&effects, &revival.store, &retry),
    );
    let duplicate = duplicate
        .unwrap()
        .expect("the fixture placement accepts the retried claim")
        .unwrap_or_else(|error| panic!("the retried Revive must replay its batch: {error:?}"));
    assert!(matches!(duplicate, RetainedReceipt::Revive(_)));
    assert!(!adapter.stale_generation.load(Ordering::SeqCst));
    sites.push(duplicate_entry);

    let (swept, publish_entry) = on_workers(&workers, WHAT, sweep(&worker, &retry));
    assert_eq!(swept.unwrap(), 1);
    sites.push(publish_entry);
    sites.extend(published(&capture, WHAT, 1));

    // Deviation: the duplicate receipt reaches the shipped Phase C directly.
    let (replayed, replay_entry) = on_workers(&workers, WHAT, phase_c(&effects, &retry, duplicate));
    assert_eq!(replayed.unwrap(), Confirmed::Replayed(()));
    sites.push(replay_entry);
    assert_eq!(capture.matching(PUBLISHED, &[]).len(), 1);

    let (active, revived) = on_fixture_thread(&setup, || async {
        (revival.snapshot().await, revival.revived_events().await)
    });
    let source = revival.reviving.retained_runtime_binding().unwrap();
    let binding = active.sandbox.runtime.as_ref().unwrap();
    assert_eq!(active.sandbox.status, SandboxStatus::Active);
    assert_eq!(
        active.sandbox.lifecycle.home,
        revival.reviving.lifecycle.home
    );
    assert_eq!(binding.runtime_id, source.runtime_id);
    assert_eq!(binding.runtime_version, source.runtime_version);
    assert_eq!(binding.provision_generation, Some(retry.runtime_generation));
    assert_eq!(binding.boot_id.as_deref(), Some("c".repeat(32).as_str()));
    assert_eq!(active.agent.status, AgentStatus::Ready);
    assert_eq!(
        active.agent.conversation.conversation_id,
        revival.agent.conversation.conversation_id
    );
    assert_eq!(
        active.agent.conversation.runtime_generation,
        Some(retry.runtime_generation)
    );
    assert_eq!(active.cursor, before.cursor, "the output cursor is unmoved");
    assert_eq!(revived, revived_before + 1, "one Revived event");
    let original = revival.command.as_ref().unwrap();
    let runnable = active.command.unwrap();
    assert_eq!(runnable.receipt, original.receipt);
    assert_eq!(runnable.revision, original.revision + 1);
    assert_eq!(runnable.status, AgentResponseStatus::Queued);
    let (_, _, attempts, executions) = revival.provider();
    assert_eq!((attempts, executions), (3, 1));
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

/// Fail the final event write after staging the Agent, history and wake
/// command. A fresh worker must replay the provider receipt exactly once.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a failpoint-enabled replica set"]
fn revived_event_write_conflict_leaves_the_original_command_for_the_next_worker() {
    const WHAT: &str = "revive-event-conflict";
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || Revival::admit(true));
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let worker = || {
        on_fixture_thread(&setup, || {
            production_worker(&revival.store, &revival.custody, &adapter)
        })
        .0
    };
    let workers = Workers::new(TWO_MIB);
    let held = adapter.hold_next_reply();
    let admin = revival.client.database("admin");
    let ((failed, first), (before, events, armed)) = alongside(
        &setup,
        &workers,
        WHAT,
        sweep(&worker(), &revival.revive),
        || {
            held.change(async {
                let armed = admin
                    .run_command(doc! {
                        "configureFailPoint": "failCommand", "mode": {"times": 1_i32},
                        "data": {
                            "failCommands": ["insert"],
                            "namespace": format!("{}.sandbox_events", revival.db),
                            "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"],
                        },
                    })
                    .await
                    .unwrap();
                (
                    revival.snapshot().await,
                    revival.revived_events().await,
                    armed,
                )
            })
        },
    );
    on_fixture_thread(&setup, || async {
        let disarmed = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        let hits = |reply: &Document| {
            reply
                .get_i64("count")
                .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
        };
        assert_eq!(hits(&disarmed) - hits(&armed), 1);
        assert!(matches!(failed, Err(SandboxStoreError::Unavailable(_))));
        assert_eq!(revival.snapshot().await, before);
        assert_eq!(revival.revived_events().await, events);
    });
    let (retried, second) = on_workers(&workers, WHAT, sweep(&worker(), &revival.revive));
    workers.verify([first, second]);
    assert_eq!(retried.unwrap(), 1);
    assert_eq!(revival.provider().3, 1);
    on_fixture_thread(&setup, || async {
        let after = revival.snapshot().await;
        assert_eq!(after.sandbox.status, SandboxStatus::Active);
        assert_eq!(after.sandbox.lifecycle.home, before.sandbox.lifecycle.home);
        assert_eq!(after.agent.status, AgentStatus::Ready);
        assert_eq!(
            after.agent.conversation.conversation_id,
            before.agent.conversation.conversation_id
        );
        assert_eq!(revival.revived_events().await, events + 1);
        let original = before.command.unwrap();
        let queued = after.command.unwrap();
        assert_eq!(queued.receipt, original.receipt);
        assert_eq!(queued.revision, original.revision + 1);
        assert_eq!(queued.status, AgentResponseStatus::Queued);
    });
    on_fixture_thread(&setup, move || revival.remove());
}

struct ReacquiredReviveReceiver(MongoOperationGrant);

#[async_trait::async_trait]
impl SandboxReceiverCustody for ReacquiredReviveReceiver {
    async fn confirm_operation(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        if self
            .0
            .committed_grant(scope, CustodyRequest::Operation(claim))
            .await?
            .is_none()
        {
            return Ok(None);
        }
        UpdateFixtureReceiver(self.0.store.as_ref().clone())
            .confirm_operation(scope, claim)
            .await
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_reopens_after_reacquiring_fence_thirteen() {
    const WHAT: &str = "revive-reacquired-fence";
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || async {
        let mut revival = Revival::admit(false).await;
        revival
            .sandboxes()
            .update_one(
                doc! {"_id": revival.reviving.id.as_str()},
                doc! {"$set": {"op_lease.op_fence": 12_i64}},
            )
            .await
            .unwrap();
        revival.revive = revival
            .store
            .read_admitted_sandbox_operation(
                &revival.reviving.id,
                layer2_core::sandbox_shard_id(revival.reviving.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(revival.revive.lease.op_fence, 12);
        revival
    });
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let worker = on_fixture_thread(&setup, || async {
        let worker = retained_worker(revival.store.clone(), adapter.clone()).await;
        let effects =
            retained_effects(&worker, &revival.store, &revival.custody, adapter.clone()).await;
        worker
            .install_scoped_operations(
                revival.store.clone(),
                ReacquiredReviveReceiver(MongoOperationGrant {
                    store: revival.store.clone(),
                    routing: fixture_placement(&revival.revive),
                }),
                effects,
            )
            .unwrap();
        worker
    });
    let workers = Workers::new(TWO_MIB);
    adapter.lose_next_reply();
    let (first, _) = on_workers(&workers, WHAT, sweep(&worker, &revival.revive));
    assert_eq!(first.unwrap(), 1, "a lost reply leaves a durable retry");
    assert_eq!(adapter.replies(), (0, 1));

    let next = on_fixture_thread(&setup, || claim_reopen_at_fence_thirteen(&revival));
    let (second, _) = on_workers(&workers, WHAT, sweep(&worker, &next));
    assert_eq!(second.unwrap(), 1, "reacquired Revive must publish");
    assert_eq!(adapter.replies(), (1, 1));
    assert_eq!(revival.provider(), (0, 0, 2, 1));
    on_fixture_thread(&setup, || async {
        let active = revival.snapshot().await;
        assert_eq!(active.sandbox.status, SandboxStatus::Active);
        assert_eq!(
            active.sandbox.lifecycle.home,
            revival.reviving.lifecycle.home
        );
        assert_eq!(active.agent.status, AgentStatus::Ready);
        assert_eq!(
            active.agent.conversation.conversation_id,
            revival.agent.conversation.conversation_id
        );
        let row = revival.row().await;
        for field in ["op_lease", "op_terminal_result"] {
            let record = row.get_document(field).unwrap();
            assert_eq!(record.get_i64("op_fence").unwrap(), 13, "{field}");
        }
        let owner = row.get_document("sandbox_receiver_owner").unwrap();
        assert!(owner.get_i64("epoch").unwrap() > next.owner_epoch as i64);
    });
    on_fixture_thread(&setup, move || revival.remove());
}

async fn claim_reopen_at_fence_thirteen(revival: &Revival) -> OperationContext {
    let retry = wait_for_retry(&revival.store, &revival.revive).await;
    let row = revival.row().await;
    let incarnation = row.get_document("op_receiver_incarnation").unwrap();
    assert_eq!(incarnation.get_i64("operation_fence").unwrap(), 12);
    let owner: layer3_adapter::owner_protocol::SandboxTransportOwner =
        mongodb::bson::deserialize_from_document(
            row.get_document("sandbox_receiver_owner").unwrap().clone(),
        )
        .unwrap();
    let handle = RuntimeHandle::new(incarnation.get_str("runtime_id").unwrap());
    assert!(row.get_document("op_revive_dispatch").is_ok());
    let filter = doc! {"_id": revival.reviving.id.as_str()};
    revival
        .sandboxes()
        .update_one(
            filter.clone(),
            doc! {"$set": {"op_lease.lease_until_ms": 0_i64}},
        )
        .await
        .unwrap();
    let mut expired = retry.clone();
    expired.lease.lease_until_ms = 0;
    let Confirmed::Applied(next) = revival
        .store
        .sandbox_phases("reviving")
        .claim_expired_operation(&expired, &expired.lease.owner_member, expired.owner_epoch)
        .await
        .unwrap()
    else {
        panic!("expected the same member to reacquire its expired lease");
    };
    assert_eq!(next.lease.op_fence, 13);
    assert_eq!(next.keys(), retry.keys());
    assert_eq!(
        revival
            .store
            .refresh_incarnation_context(&retry)
            .await
            .unwrap(),
        Some(next.clone())
    );
    assert!(revival
        .store
        .bound_receiver_matches(&next, &handle, &owner.runtime)
        .await
        .unwrap());
    assert!(!revival
        .store
        .bound_receiver_matches(&retry, &handle, &owner.runtime)
        .await
        .unwrap());
    assert!(!revival
        .store
        .bound_receiver_matches(
            &next,
            &RuntimeHandle::new("fixture-other-runtime"),
            &owner.runtime
        )
        .await
        .unwrap());
    let mut wrong_home = owner.runtime.clone();
    wrong_home.home_identity = "d".repeat(43);
    assert!(!revival
        .store
        .bound_receiver_matches(&next, &handle, &wrong_home)
        .await
        .unwrap());
    for (field, wrong) in [
        (
            "op_receiver_incarnation.operation_id",
            mongodb::bson::Bson::String("other-operation".into()),
        ),
        (
            "op_receiver_incarnation.member",
            mongodb::bson::Bson::String("other-member".into()),
        ),
        (
            "op_receiver_incarnation.phase",
            mongodb::bson::Bson::String("fencing_rollback".into()),
        ),
        (
            "op_receiver_incarnation.operation_fence",
            mongodb::bson::Bson::Int64(14),
        ),
    ] {
        revival
            .sandboxes()
            .update_one(filter.clone(), doc! {"$set": {field: wrong}})
            .await
            .unwrap();
        let matched = revival
            .store
            .bound_receiver_matches(&next, &handle, &owner.runtime)
            .await;
        if field == "op_receiver_incarnation.member" {
            // Changing only the member contradicts the stored owner binding.
            assert!(matches!(matched, Err(SandboxStoreError::Corrupt(message))
                if message == "invalid Sandbox receiver incarnation binding"));
        } else {
            assert!(!matched.unwrap(), "{field}");
        }
        revival
            .sandboxes()
            .update_one(
                filter.clone(),
                doc! {"$set": {"op_receiver_incarnation": incarnation}},
            )
            .await
            .unwrap();
    }
    next
}

/// The admitted deadline has passed before the sweep. The claim
/// installs deadline R1, the dispatcher fences the recorded Resume permit,
/// proves the retained compute absent and publishes the rollback, which
/// fails the wake command with the Revive timeout.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_deadline_rollback_fails_the_wake_command_on_two_mib_workers() {
    const WHAT: &str = "revive-deadline-rollback";
    record_environment(WHAT);
    let setup = setup_runtime();
    let (revival, permit) = on_fixture_thread(&setup, || async {
        let revival = Revival::admit(true).await;
        let permit = revival.reserve_resume_permit().await;
        revival.expire_deadline().await;
        (revival, permit)
    });
    revival.runtime.allow_rollback();
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let mut sites = sweep_until_settled(&setup, &workers, WHAT, &revival, &worker);
    sites.extend(rolled_back(&capture, WHAT, "Deadline"));
    assert!(capture.matching(RESUMED, &[]).is_empty(), "no Resume");
    assert!(capture.matching(SENT, &[]).is_empty(), "no batch was sent");
    let paused = on_fixture_thread(&setup, || revival.snapshot());
    assert_eq!(paused.sandbox.status, SandboxStatus::Paused);
    assert!(paused.sandbox.runtime.is_none());
    let outcome = layer2_core::sandbox::SandboxLifecycleResult::observe(
        &paused.sandbox,
        None,
        std::time::SystemTime::now(),
        false,
    )
    .expect("published Revive failure must be observable on the retained Sandbox");
    assert_eq!(
        outcome.operation_id.as_deref(),
        Some(revival.revive.lease.op_id.as_str())
    );
    assert_eq!(outcome.code, Some("sandbox_revive_timeout"));
    assert!(!outcome.continuing);
    assert!(paused.sandbox.pending_followup_update().is_none());
    assert_eq!(
        paused.sandbox.retained_runtime_binding(),
        revival.reviving.retained_runtime_binding()
    );
    assert_eq!(
        paused.sandbox.lifecycle.home,
        revival.reviving.lifecycle.home
    );
    assert_eq!(
        paused.sandbox.credential.current,
        revival.reviving.credential.current
    );
    assert_eq!(paused.agent.status, AgentStatus::Paused);
    assert_eq!(paused.agent.conversation, revival.agent.conversation);
    let original = revival.command.as_ref().unwrap();
    let failed = paused.command.unwrap();
    assert_eq!(failed.receipt, original.receipt);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(failed.revision, original.revision + 1);
    assert_eq!(
        failed.work.failure.unwrap().code,
        CommandFailureCode::SandboxReviveTimeout
    );
    let (fenced, _) = revival.runtime.adapter.closure();
    assert!(fenced.contains(&permit.operation_id), "{fenced:?}");
    assert_eq!(revival.provider(), (0, 0, 0, 0), "no launch and no batch");
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

/// R1 is installed with the same fence while the receiver holds the
/// applied batch reply. The late Phase C publication is superseded and
/// changes nothing. The next sweep fences the launched successor, suspends
/// it, proves it absent and publishes the rollback.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn revive_late_publication_loses_to_same_fence_rollback_on_two_mib_workers() {
    const WHAT: &str = "revive-late-publication";
    record_environment(WHAT);
    let setup = setup_runtime();
    let revival = on_fixture_thread(&setup, || Revival::admit(true));
    revival.runtime.allow_rollback();
    let adapter = Arc::new(Interposer::new(revival.runtime.adapter.clone(), None));
    let (worker, _) = on_fixture_thread(&setup, || {
        production_worker(&revival.store, &revival.custody, &adapter)
    });
    let held = adapter.hold_next_reply();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let started = std::time::Instant::now();
    let ((swept, entry), fenced) = alongside(
        &setup,
        &workers,
        WHAT,
        sweep(&worker, &revival.revive),
        || {
            held.change(async {
                let phases = revival.store.sandbox_phases("reviving");
                let stale = phases
                    .mark_fencing_rollback(&revival.revive, Some(RollbackCause::EffectRefused))
                    .await
                    .unwrap();
                assert_eq!(stale, Confirmed::Superseded);
                let bound = phases
                    .refresh_incarnation(&revival.revive)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(bound.lease.op_fence, revival.revive.lease.op_fence);
                assert!(bound.owner_epoch > revival.revive.owner_epoch);
                let marked = phases
                    .mark_fencing_rollback(&bound, Some(RollbackCause::EffectRefused))
                    .await
                    .unwrap();
                assert_eq!(marked, Confirmed::Applied(RollbackCause::EffectRefused));
                revival.snapshot().await
            })
        },
    );
    let elapsed = started.elapsed();
    eprintln!("worker-stack {WHAT} elapsed={elapsed:?}");
    assert_eq!(
        swept.unwrap(),
        0,
        "a superseded publication completes no work"
    );
    assert!(elapsed < RENEWAL_TICK, "{WHAT}: {elapsed:?}");
    assert_eq!(adapter.replies(), (1, 0));
    let mut sites = vec![entry];
    sites.extend(dispatched(&capture, WHAT));
    sites.extend(refused(&capture, WHAT, &["Some(Superseded)"]));
    let (late, claim) = on_fixture_thread(&setup, || async {
        let id = &revival.reviving.id;
        let shard = layer2_core::sandbox_shard_id(id.as_str());
        let claim = revival
            .store
            .read_admitted_sandbox_operation(id, shard)
            .await
            .unwrap()
            .unwrap();
        (revival.snapshot().await, claim)
    });
    assert_eq!(late, fenced, "the late publication changed nothing");
    assert_eq!(late.agent, revival.agent);
    assert_eq!(late.command, revival.command);
    assert_eq!(claim.lease.op_fence, revival.revive.lease.op_fence);
    assert_eq!(claim.lease.phase, OpExecPhase::FencingRollback);

    sites.extend(sweep_until_settled(
        &setup, &workers, WHAT, &revival, &worker,
    ));
    sites.extend(rolled_back(&capture, WHAT, "EffectRefused"));
    let paused = on_fixture_thread(&setup, || revival.snapshot());
    let source = revival.reviving.retained_runtime_binding().unwrap();
    let retained = paused.sandbox.retained_runtime_binding().unwrap();
    assert_eq!(paused.sandbox.status, SandboxStatus::Paused);
    assert!(paused.sandbox.runtime.is_none());
    assert_eq!(
        paused.sandbox.lifecycle.home,
        revival.reviving.lifecycle.home
    );
    assert_eq!(retained.runtime_id, source.runtime_id);
    assert_eq!(
        retained.provision_generation,
        Some(revival.revive.runtime_generation)
    );
    assert!(retained.boot_id.is_none());
    assert_eq!(paused.agent, revival.agent);
    let original = revival.command.as_ref().unwrap();
    let failed = paused.command.unwrap();
    assert_eq!(failed.receipt, original.receipt);
    assert_eq!(failed.status, AgentResponseStatus::Failed);
    assert_eq!(failed.revision, original.revision + 1);
    assert_eq!(
        failed.work.failure.unwrap().code,
        CommandFailureCode::RuntimeUnavailable
    );
    let resume = revival
        .revive
        .keys()
        .supervisor_operation_key("revive.resume");
    let (fenced_launches, _) = revival.runtime.adapter.closure();
    assert!(
        fenced_launches.contains(resume.as_str()),
        "{fenced_launches:?}"
    );
    let (suspends, launches, _, executions) = revival.provider();
    assert_eq!((suspends, launches, executions), (1, 0, 1));
    on_fixture_thread(&setup, move || revival.remove());
    workers.verify(sites);
}

/// The mixed-slot selector's Revive: three retained Agents with a pending
/// follow-up image, resumed and dispatched by the selector's own fixture
/// batch, in which one slot reports its conversation unavailable.
struct Mixed {
    client: mongodb::Client,
    db: String,
    store: Arc<MongoSandboxStore>,
    reviving: Sandbox,
    agents: [Agent; 3],
    bad: AgentId,
    stream_id: String,
    logs: Vec<Vec<AgentLogEntry>>,
    ctx: OperationContext,
    rt_op_id: String,
    authority_fence: i64,
    followup: String,
    effects: Arc<RetainedSandboxEffects>,
    _worker: Arc<SandboxWorker>,
}

impl Mixed {
    async fn dispatch(failed_index: usize) -> (Self, RetainedReviveBatch) {
        let (client, db, store) = database().await;
        let store = Arc::new(store);
        let at = layer2_core::now_rfc3339();
        let followup = format!("ghcr.io/fixture/runtime@sha256:{}", "c".repeat(64));
        let (reviving, agents) = store
            .admit_retained_reopen_slots(&at, &followup, None)
            .await;
        assert_eq!(reviving.pending_followup_update(), Some(followup.as_str()));
        let rows = client.database(&db).collection::<Document>("agents");
        let first = &agents[0];
        let stream_id = uuid::Uuid::new_v4().to_string();
        let conversation_id = first.conversation.conversation_id.clone().unwrap();
        let checkpoint = AgentMessageCheckpoint {
            version: 1,
            update_id: uuid::Uuid::new_v4().to_string(),
            update_fingerprint: "a".repeat(64),
            native_conversation_id: conversation_id.clone(),
            runtime_generation: reviving.lifecycle.runtime_generation_high_water,
            active_turn: first.conversation.active_turn,
            after_seq: first.conversation.last_seq,
            assembly: Default::default(),
            outcome: AgentUpdateOutcome {
                appended: Vec::new(),
                turn_closed: false,
            },
            output: Some(RuntimeOutputSource {
                stream_id: stream_id.clone(),
                cursor: 7,
                native_conversation_id: conversation_id,
                payload_sha256: "a".repeat(64),
            }),
        };
        checkpoint.validate().unwrap();
        let checkpoint = mongodb::bson::serialize_to_document(&checkpoint).unwrap();
        let saved = rows
            .update_one(
                doc! {"_id": first.id.as_str()},
                doc! {"$set": {"agent_message_checkpoint": checkpoint}},
            )
            .await
            .unwrap();
        assert_eq!(saved.matched_count, 1);
        let source = reviving.retained_runtime_binding().unwrap().clone();
        let mut logs = Vec::with_capacity(agents.len());
        for agent in &agents {
            let prior = doc! {
                "version": 1_i64,
                "runtime_id": &source.runtime_id,
                "provision_generation": 1_i64,
                "boot_id": "a".repeat(32),
                "rt_op_id": "fixture-previous-reopen",
                "authority_fence": 1_i64,
                "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
                "conversation_generation": 1_i64,
                "stream_id": mongodb::bson::Bson::Null,
            };
            let attached = rows
                .update_one(
                    doc! {"_id": agent.id.as_str()},
                    doc! {"$set": {"runtime_attachment": prior}},
                )
                .await
                .unwrap();
            assert_eq!(attached.matched_count, 1);
            let log = store.agent_log(&agent.id, 0, 10).await.unwrap();
            assert_eq!(log.len(), 2);
            logs.push(log);
        }
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let ctx = store
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            boot_id: "b".repeat(32),
        };
        let observed: RuntimeStatus = serde_json::from_value(serde_json::json!({
            "sandbox_id": runtime.sandbox_id,
            "generation": runtime.generation,
            "home_identity": runtime.home_identity,
            "boot_id": runtime.boot_id,
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        let slots = agents
            .iter()
            .map(|agent| {
                (
                    agent,
                    ReopenAgent {
                        agent_id: AgentSlot::new(agent.id.to_string()),
                        conversation_id: ConversationId::new(
                            agent.conversation.conversation_id.as_deref().unwrap(),
                        ),
                        cwd: format!("/home/test/work/{}", agent.id),
                        home: format!("/home/test/agent/{}", agent.id),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )
            })
            .collect();
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &ctx.lease,
                originating_fence: ctx.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime,
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            CredentialPlan {
                value: RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            Vec::new(),
            slots,
        )
        .unwrap();
        let rt_op_id = batch.request().request.rt_op_id.clone();
        let authority_fence = i64::try_from(batch.request().authority_fence).unwrap();
        let bad = agents[failed_index].id.clone();
        let adapter = Arc::new(Interposer::new(
            Arc::new(RetainedRuntimeObservation::observing_reopen(
                observed.clone(),
                source.runtime_version.clone(),
            )),
            Some(bad.clone()),
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let (handle, resumed) = retained_fixture_scope(
            &store,
            &ctx,
            "fixture-version",
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            ),
        )
        .await
        .unwrap();
        assert_eq!(resumed, observed);
        let receipt = retained_dispatch_fixture_scope(
            &store,
            &ctx,
            worker.dispatch_retained_reopen(&store, &ctx, &reviving, &handle, &resumed, batch),
        )
        .await
        .unwrap();
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
        let effects = Arc::new(retained_effects(&worker, &store, &custody, adapter).await);
        let mixed = Self {
            client,
            db,
            store,
            reviving,
            agents,
            bad,
            stream_id,
            logs,
            ctx,
            rt_op_id,
            authority_fence,
            followup,
            effects,
            _worker: worker,
        };
        (mixed, receipt)
    }

    /// The selector's terminal readback: Active with the follow-up target
    /// retained, two Agents reopened on the original conversations and one
    /// failed, each with its original history followed by the reopen.
    async fn verify(self) {
        let active = self
            .store
            .get_sandbox(&self.reviving.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(
            active.pending_followup_update(),
            Some(self.followup.as_str())
        );
        assert!(active.runtime_update_request().is_none());
        let source = self.reviving.retained_runtime_binding().unwrap();
        let runtime = active.runtime.as_ref().unwrap();
        assert_eq!(runtime.runtime_version, source.runtime_version);
        assert_eq!(
            runtime.provision_generation,
            Some(self.ctx.runtime_generation)
        );
        assert_eq!(active.lifecycle.home, self.reviving.lifecycle.home);
        let rows = self
            .client
            .database(&self.db)
            .collection::<Document>("agents");
        let generation = i64::try_from(self.ctx.runtime_generation).unwrap();
        for (original, original_log) in self.agents.iter().zip(&self.logs) {
            let published = self.store.get_agent(&original.id).await.unwrap().unwrap();
            let authority = rows
                .find_one(doc! {"_id": original.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            let status = if original.id == self.bad {
                assert!(!authority.contains_key("runtime_attachment"));
                assert_eq!(
                    published.failure.as_ref().unwrap().class,
                    "conversation_unavailable"
                );
                assert_eq!(
                    published.conversation.runtime_generation,
                    original.conversation.runtime_generation
                );
                AgentStatus::Failed
            } else {
                let stream = (original.id == self.agents[0].id).then_some(self.stream_id.as_str());
                let conversation = original.conversation.conversation_id.as_deref().unwrap();
                assert_eq!(
                    authority.get_document("runtime_attachment").unwrap(),
                    &doc! {
                        "version": 1_i64,
                        "runtime_id": &runtime.runtime_id,
                        "provision_generation": generation,
                        "boot_id": runtime.boot_id.as_deref().unwrap(),
                        "rt_op_id": &self.rt_op_id,
                        "authority_fence": self.authority_fence,
                        "conversation_id": conversation,
                        "conversation_generation": generation,
                        "stream_id": stream,
                    }
                );
                assert!(published.failure.is_none());
                assert_eq!(
                    published.conversation.runtime_generation,
                    Some(self.ctx.runtime_generation)
                );
                AgentStatus::Ready
            };
            assert_eq!(published.status, status);
            assert_eq!(
                published.conversation.conversation_id,
                original.conversation.conversation_id
            );
            let logs = self.store.agent_log(&original.id, 0, 10).await.unwrap();
            assert!(logs.starts_with(original_log));
            let appended = &logs[original_log.len()..];
            if status == AgentStatus::Ready {
                assert_eq!(appended.len(), 2);
                assert_eq!(appended[0].seq, original.conversation.last_seq + 1);
                assert_eq!(
                    appended[0].kind,
                    AgentLogKind::ConversationOpened {
                        conversation_id: original.conversation.conversation_id.clone().unwrap(),
                        runtime_generation: self.ctx.runtime_generation,
                    }
                );
            } else {
                assert_eq!(appended.len(), 1);
            }
            let status_entry = appended.last().unwrap();
            assert_eq!(
                status_entry.kind,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: status,
                }
            );
            assert_eq!(published.conversation.last_seq, status_entry.seq);
        }
        self.client.database(&self.db).drop().await.unwrap();
    }
}

/// Both mixed-slot attempts publish through the shipped Phase C. The
/// publication verifies the faulted and reopened slots, publishes two Ready
/// Agents and one Failed Agent, and continues the retained image update,
/// which stays deferred on the Active row as the selector asserts.
/// Deviation: the selector's fixture batch cannot be produced by a sweep, so
/// its Phase B runs on the fixture thread and the receipt reaches the
/// shipped `RetainedSandboxEffects::commit_phase_c` on the workers.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn mixed_revive_publication_continues_the_retained_update_on_two_mib_workers() {
    const WHAT: &str = "revive-mixed-followup";
    record_environment(WHAT);
    let setup = setup_runtime();
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let mut sites = Vec::new();
    let mut settled = Vec::new();
    // No lease renewer runs in this direct Phase C fixture. Publish each
    // receipt before setting up another independent database.
    for failed_index in [0, 1] {
        let (mixed, receipt) = on_fixture_thread(&setup, || Mixed::dispatch(failed_index));
        let receipt = RetainedReceipt::Revive(Box::new(receipt));
        let (result, entry) =
            on_workers(&workers, WHAT, phase_c(&mixed.effects, &mixed.ctx, receipt));
        assert_eq!(result.unwrap(), Confirmed::Applied(()));
        eprintln!(
            "worker-stack {WHAT} published operation={} faulted={}",
            mixed.ctx.lease.op_id, mixed.bad
        );
        sites.push(entry);
        settled.push(mixed);
    }
    let counts = [("ready_count", "2"), ("failed_count", "1")];
    sites.extend(capture.sites(WHAT, PUBLISHED, &counts));
    assert_eq!(capture.matching(PUBLISHED, &counts).len(), 2);
    let terminal = [("event", "terminal_applied"), ("kind", "ReviveSandbox")];
    sites.extend(capture.sites(WHAT, DISPATCH, &terminal));
    assert_eq!(capture.matching(DISPATCH, &terminal).len(), 2);
    let mut continued = capture.matching(DEFERRED, &[]);
    continued.extend(capture.matching(FOLLOWUP_FAILED, &[]));
    assert_eq!(continued.len(), 2, "each publication continued the update");
    for marker in continued {
        eprintln!("worker-stack marker {WHAT}: {marker:?}");
        sites.push((format!("{WHAT}: image update follow-up"), marker.site));
    }
    for mixed in settled {
        on_fixture_thread(&setup, move || mixed.verify());
    }
    workers.verify(sites);
}
