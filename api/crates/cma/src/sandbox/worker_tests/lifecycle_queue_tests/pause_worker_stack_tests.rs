//! Production stack witnesses for the retained Pause selectors on Tokio
//! workers with a requested stack of 2 MiB.
//!
//! `pause_waits_for_pod_absence_and_keeps_bound_home` and
//! `cancel_pause_reuses_live_runtime_and_releases_exact_hold_after_restart`
//! call `execute_admitted` inside the fixture receiver scope. Here a
//! production-composed worker (`install_scoped_operations` with
//! `RetainedSandboxEffects`) claims the same admitted operation through the
//! body of the Sandbox scheduler's sweep task, `run_due_in`, polled as a task
//! of the measured workers. Fixtures, the selector's pre-restart Pause and
//! every readback run on the large-stack setup runtime.
//!
//! The provider reproduces the selectors' `RetainedRuntimeObservation` for
//! the calls a retained Pause and its cancellation make; its fields are
//! private to these tests. It records the thread of every provider call, so
//! each witness shows where the production branch reached the provider.
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use layer2_core::diagnostic_context::DiagnosticContext;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandStore as _, AgentResponseStatus,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentLogStore as _, AgentStore as _, SandboxEventStore as _, SandboxStore as _,
    SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxEventKind, SandboxStatus};
use layer3_adapter::{
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeTransitionPermit, SandboxAdapter,
};
use mongodb::bson::{doc, Document};
use tracing::Instrument as _;

use super::b3_mongo_contracts::{retained_worker, retained_worker_with_funding};
use super::retained_provider_fixture::{retained_fixture_scope, RetainedFixtureReceiver};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, site, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::funding::{FundingError, NoopFundingAdapter, SandboxFundingAdapter};
use crate::sandbox::native_image_update::NativeImageUpdate;
use crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceProof, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::harness::Harness;
use crate::store::MongoSandboxStore;

const SETUP_STACK: usize = 64 * 1024 * 1024;
const PAUSE: &str = "pause";
const CANCEL: &str = "pause-cancel";
const DISPATCH: &str = "Sandbox operation dispatch";
const COMPLETED: &str = "Sandbox operation dispatch completed";

/// The selectors' retained provider, limited to the Pause and cancellation
/// calls. Every call records the thread that made it.
#[derive(Default)]
struct PauseProvider {
    checking_absence: tokio::sync::Notify,
    compute_absent: tokio::sync::Notify,
    absence_confirmed: AtomicBool,
    suspend_calls: AtomicUsize,
    cancellation_boot: std::sync::Mutex<Option<String>>,
    cancellation_credentials_unavailable: AtomicBool,
    cancellation_fence_error: std::sync::Mutex<Option<layer3_adapter::AdapterError>>,
    fenced_permit: std::sync::Mutex<Option<RuntimeTransitionPermit>>,
    absence_request: std::sync::Mutex<Option<RuntimeAdoptionRequest>>,
    physical_transitions: std::sync::Mutex<Vec<RuntimeTransitionPermit>>,
    calls: std::sync::Mutex<Vec<(String, Site)>>,
}

impl PauseProvider {
    fn record(&self, call: &str) {
        let entry = site();
        self.calls
            .lock()
            .unwrap()
            .push((format!("provider {call}"), entry));
    }

    fn take_calls(&self) -> Vec<(String, Site)> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn apply_physical_transition(
        &self,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        let mut applied = self.physical_transitions.lock().unwrap();
        if let Some(original) = applied
            .iter()
            .find(|original| original.operation_id == permit.operation_id)
        {
            if original != permit {
                return Err(layer3_adapter::AdapterError::OperationIdentityConflict(
                    "fixture provider transition changed its original permit".into(),
                ));
            }
            return Ok(());
        }
        applied.push(permit.clone());
        Ok(())
    }
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for PauseProvider {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("a retained Pause opens no conversation")
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("Pause must keep its runtime")
    }

    async fn resources(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("Pause must rely on exact compute observation")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Pause must keep its provider object and home")
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> layer3_adapter::Result<RuntimeTransitionPermit> {
        self.record("prepare");
        let authority = request
            .spec
            .home_volume
            .as_ref()
            .unwrap()
            .receipt
            .native_authority
            .as_ref()
            .unwrap();
        Ok(RuntimeTransitionPermit {
            runtime: request.handle.clone(),
            generation: request.generation,
            controller_uid: authority.sandbox_uid.clone(),
            resource_version: "fixture-version".into(),
            operation_id: operation_id.into(),
            action,
        })
    }

    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.record("suspend");
        self.suspend_calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(permit.runtime, request.handle);
        assert_eq!(permit.generation, request.generation);
        assert_eq!(
            permit.action,
            layer3_adapter::RuntimeTransitionAction::Suspend
        );
        self.apply_physical_transition(permit)
    }

    async fn verify_suspended_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<()> {
        self.record("absence");
        *self.absence_request.lock().unwrap() = Some(request.clone());
        self.checking_absence.notify_one();
        self.compute_absent.notified().await;
        self.absence_confirmed.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.record("fence");
        assert_eq!(request.handle, permit.runtime);
        assert_eq!(request.generation, permit.generation);
        if let Some(error) = self.cancellation_fence_error.lock().unwrap().take() {
            return Err(error);
        }
        *self.fenced_permit.lock().unwrap() = Some(permit.clone());
        Ok(())
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeInspection>> {
        self.record("inspect");
        assert!(self.fenced_permit.lock().unwrap().is_some());
        let boot_id = self.cancellation_boot.lock().unwrap().clone().unwrap();
        let status = serde_json::from_value(serde_json::json!({
            "sandbox_id": request.spec.sandbox_id,
            "generation": request.generation,
            "home_identity": request.spec.home_volume.as_ref().unwrap().identity().unwrap(),
            "boot_id": boot_id,
            "installation_ready": true,
            "credential_ready": !self.cancellation_credentials_unavailable.load(Ordering::SeqCst),
            "restore_pending": false,
            "agent_processes": 0,
        }))
        .unwrap();
        Ok(Some(layer3_adapter::RuntimeInspection {
            observation: layer3_adapter::RuntimeObservation {
                sandbox_id: request.spec.sandbox_id.clone(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: "fixture-image".into(),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                lifecycle: layer3_adapter::RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(status),
        }))
    }
}

/// Starts `build`'s future on a large-stack thread against the setup
/// runtime, so fixture futures need not be `Send` and never run on a
/// measured worker.
fn spawn_setup<T, F>(
    setup: &tokio::runtime::Runtime,
    build: impl FnOnce() -> F + Send + 'static,
) -> std::thread::JoinHandle<T>
where
    T: Send + 'static,
    F: Future<Output = T>,
{
    let handle = setup.handle().clone();
    std::thread::Builder::new()
        .name("worker-stack-fixture-thread".into())
        .stack_size(SETUP_STACK)
        .spawn(move || handle.block_on(build()))
        .unwrap()
}

fn join_setup<T>(thread: std::thread::JoinHandle<T>) -> T {
    thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn on_setup<T, F>(setup: &tokio::runtime::Runtime, build: impl FnOnce() -> F + Send + 'static) -> T
where
    T: Send + 'static,
    F: Future<Output = T>,
{
    join_setup(spawn_setup(setup, build))
}

/// The body of the Sandbox scheduler's sweep task: `SandboxScheduler` spawns
/// a `sandbox_scheduler` diagnostic scope around the boxed
/// `RoutedSweep::run_due`, which takes foreground priority and awaits the
/// routed `run_due_in`. Only the witness span is added around it.
fn scheduled_sweep(
    worker: Arc<SandboxWorker>,
    label: &'static str,
) -> BoxFuture<'static, Result<usize, SandboxStoreError>> {
    let routing = DispatchRouting::fixture();
    let sweep: BoxFuture<'static, Result<usize, SandboxStoreError>> = Box::pin(async move {
        let _priority = crate::background::shared().foreground();
        worker.run_due_in(SystemTime::now(), &routing).await
    });
    Box::pin(
        DiagnosticContext::background("sandbox_scheduler")
            .scope(sweep)
            .instrument(tracing::info_span!("worker-stack", witness = label)),
    )
}

/// The one marker with `message` and `pairs` emitted inside the production
/// entry labelled `label`.
fn labelled(
    capture: &Capture,
    label: &str,
    message: &str,
    pairs: &[(&str, &str)],
) -> (String, Site) {
    let mut found: Vec<_> = capture
        .matching(message, pairs)
        .into_iter()
        .filter(|marker| marker.label.as_deref() == Some(label))
        .collect();
    assert_eq!(found.len(), 1, "{label}: `{message}` {pairs:?} {found:?}");
    let marker = found.remove(0);
    eprintln!("worker-stack marker {label}: {marker:?}");
    (format!("{label}: {message}"), marker.site)
}

fn call_names(calls: &[(String, Site)]) -> Vec<&str> {
    calls.iter().map(|(name, _)| name.as_str()).collect()
}

/// `trace_dispatch` identifies the Sandbox by this digest.
fn sandbox_sha256(id: &layer2_core::SandboxId) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(id.as_str()))
}

struct FundingObservation {
    runtime: layer2_core::sandbox::RuntimeBinding,
    home: String,
    lease: ActiveOpLease,
    site: Site,
}

struct PauseFunding {
    provider: Arc<PauseProvider>,
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
    observed: std::sync::Mutex<Vec<FundingObservation>>,
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for PauseFunding {
    async fn ensure_coverage(
        &self,
        _: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        panic!("Pause does not reserve funding")
    }

    async fn settle(&self, sandbox: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        assert!(self.provider.absence_confirmed.load(Ordering::SeqCst));
        assert_eq!(sandbox.status, SandboxStatus::Pausing);
        self.observed.lock().unwrap().push(FundingObservation {
            runtime: sandbox.runtime.as_ref().unwrap().clone(),
            home: sandbox
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            lease: sandbox.in_flight_operation().unwrap().clone(),
            site: site(),
        });
        self.started.notify_one();
        self.release.notified().await;
        Ok(())
    }

    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        panic!("Pause does not renew funding")
    }
}

struct PauseFixture {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    provider: Arc<PauseProvider>,
    worker: Arc<SandboxWorker>,
    active: Sandbox,
    operation: OperationContext,
    live: Agent,
    terminal: Vec<Agent>,
}

/// The selectors' admitted retained Pause and their `retained_worker`.
async fn admitted_pause(
    prefix: &str,
    provider: Arc<PauseProvider>,
    funding: Arc<dyn SandboxFundingAdapter>,
) -> PauseFixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("{prefix}_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
    let (active, operation, live, terminal) = store.admit_retained_pause_fixture().await;
    let worker =
        retained_worker_with_funding(store.clone(), provider.clone(), "fixture-member", funding)
            .await;
    PauseFixture {
        client,
        database,
        store,
        provider,
        worker,
        active,
        operation,
        live,
        terminal,
    }
}

/// The production registration, as in `sandbox/composition.rs`:
/// `RetainedSandboxEffects` behind the scoped operations, with the receiver
/// custody of the selectors' retained fixture scope.
async fn install_retained_effects(
    worker: &Arc<SandboxWorker>,
    client: &mongodb::Client,
    database: &str,
    store: Arc<MongoSandboxStore>,
    provider: Arc<PauseProvider>,
) {
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(client, database).await);
    let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
        .await
        .credentials;
    let effects = RetainedSandboxEffects {
        worker: Arc::downgrade(worker),
        store: store.clone(),
        managed_credentials: None,
        credential_store: custody.clone(),
        image_update: NativeImageUpdate::new(
            store.clone(),
            provider,
            Arc::new(NoopFundingAdapter),
            credentials,
            custody,
            "test".into(),
        ),
    };
    worker
        .install_scoped_operations(store.clone(), RetainedFixtureReceiver { store }, effects)
        .unwrap();
}

struct Waiting {
    sandbox: Sandbox,
    child_operation: String,
    child_deadline: i64,
}

/// Releases the provider's absence wait however the observer ends, so a
/// failed observation cannot hold the measured sweep.
struct Release<'a>(&'a tokio::sync::Notify);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

/// The selector's observation while Pause waits for provider compute
/// absence, read on the setup runtime.
async fn observe_absence_wait(fixture: Arc<PauseFixture>) -> Option<Waiting> {
    let _release = Release(&fixture.provider.compute_absent);
    let checking = fixture.provider.checking_absence.notified();
    tokio::time::timeout(Duration::from_secs(60), checking)
        .await
        .ok()?;
    let sandbox = fixture
        .store
        .get_sandbox(&fixture.active.id)
        .await
        .unwrap()?;
    let child = fixture
        .client
        .database(&fixture.database)
        .collection::<Document>("agents")
        .find_one(doc! {"_id": fixture.live.id.as_str()})
        .await
        .unwrap()?;
    let lease = child.get_document("op_lease").unwrap();
    Some(Waiting {
        sandbox,
        child_operation: lease.get_str("op_id").unwrap().to_owned(),
        child_deadline: lease.get_i64("deadline_at_ms").unwrap(),
    })
}

/// The selector's terminal readback of the published Pause.
async fn paused_readback(fixture: &PauseFixture) {
    let store = &fixture.store;
    let active = &fixture.active;
    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(paused.retained_runtime_binding(), active.runtime.as_ref());
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    let events = store.sandbox_events(&active.id, 0, 20).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Pausing,
                    to: SandboxStatus::Paused,
                }
            ))
            .count(),
        1
    );
    let parked = store.get_agent(&fixture.live.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    assert!(matches!(
        fixture
            .worker
            .execute_retained_pause(store, &fixture.operation)
            .await,
        Err(PhaseBError::CustodyLost)
    ));
    assert_eq!(
        parked.conversation.conversation_id,
        fixture.live.conversation.conversation_id
    );
    assert_eq!(
        parked.conversation.runtime_generation,
        fixture.live.conversation.runtime_generation
    );
    for agent in &fixture.terminal {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
    }
    assert_eq!(fixture.provider.suspend_calls.load(Ordering::SeqCst), 1);
    let absence = fixture
        .provider
        .absence_request
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    let binding = active.runtime.as_ref().unwrap();
    assert_eq!(absence.handle.as_str(), binding.runtime_id.as_str());
    assert_eq!(absence.generation, fixture.operation.runtime_generation);
    fixture
        .client
        .database(&fixture.database)
        .drop()
        .await
        .unwrap();
}

/// The scheduler sweep claims the admitted retained Pause and waits in Phase B
/// for exact provider compute absence while the Sandbox keeps its runtime and
/// bound Home, then publishes through Phase C.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn pause_waits_for_pod_absence_and_keeps_bound_home_on_two_mib_workers() {
    record_environment(PAUSE);
    let setup = setup_runtime();
    let provider = Arc::new(PauseProvider::default());
    let funding = Arc::new(PauseFunding {
        provider: provider.clone(),
        started: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
        observed: std::sync::Mutex::new(Vec::new()),
    });
    let adapter = funding.clone();
    let fixture = Arc::new(on_setup(&setup, move || async {
        let fixture = admitted_pause("b3_pause_absence_stack", provider, adapter).await;
        install_retained_effects(
            &fixture.worker,
            &fixture.client,
            &fixture.database,
            fixture.store.clone(),
            fixture.provider.clone(),
        )
        .await;
        fixture
    }));
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let observed = fixture.clone();
    let observed_funding = funding.clone();
    let observer = spawn_setup(&setup, move || async move {
        let _release = Release(&observed_funding.release);
        let waiting = observe_absence_wait(observed.clone()).await?;
        tokio::time::timeout(Duration::from_secs(30), observed_funding.started.notified())
            .await
            .ok()?;
        let settling = observed
            .store
            .get_sandbox(&observed.active.id)
            .await
            .unwrap()?;
        let events = observed
            .store
            .sandbox_events(&observed.active.id, 0, 20)
            .await
            .unwrap();
        assert!(!events.iter().any(|event| matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Paused,
            }
        )));
        Some((waiting, settling))
    });
    let sweep = scheduled_sweep(fixture.worker.clone(), PAUSE);
    let (swept, entry) = on_workers(&workers, PAUSE, sweep);
    let ordered = join_setup(observer);
    assert_eq!(swept.unwrap(), 1);
    let (waiting, settling) = ordered.expect("Pause waited for provider absence and funding");
    let active = &fixture.active;
    assert_eq!(settling.status, SandboxStatus::Pausing);
    assert_eq!(settling.runtime, active.runtime);
    assert_eq!(settling.lifecycle.home, active.lifecycle.home);
    let settling_lease = settling.in_flight_operation().unwrap();
    assert_eq!(settling_lease.op_id, fixture.operation.lease.op_id);
    assert_eq!(
        settling_lease.deadline_at_ms,
        fixture.operation.lease.deadline_at_ms
    );
    let funding_site = {
        let funding_observations = funding.observed.lock().unwrap();
        assert_eq!(funding_observations.len(), 1);
        let funded = &funding_observations[0];
        assert_eq!(Some(&funded.runtime), settling.runtime.as_ref());
        assert_eq!(
            funded.home,
            settling.retained_home_recovery().unwrap().home_identity
        );
        assert!(settling_lease.renews(&funded.lease));
        funded.site.clone()
    };
    assert_eq!(waiting.sandbox.status, SandboxStatus::Pausing);
    assert_eq!(waiting.sandbox.runtime, active.runtime);
    assert_eq!(waiting.sandbox.lifecycle.home, active.lifecycle.home);
    assert_eq!(waiting.child_operation, fixture.operation.lease.op_id);
    assert_eq!(
        waiting.child_deadline,
        fixture.operation.lease.deadline_at_ms
    );
    let provider = fixture.provider.take_calls();
    assert_eq!(
        call_names(&provider),
        ["provider prepare", "provider suspend", "provider absence"]
    );
    let operation = fixture.operation.lease.op_id.as_str();
    let sandbox = sandbox_sha256(&active.id);
    let mut sites = vec![entry, ("funding settle".into(), funding_site)];
    sites.extend(provider);
    sites.extend(capture.sites(
        "Phase B entry",
        DISPATCH,
        &[
            ("event", "custody_confirmed"),
            ("sandbox_sha256", sandbox.as_str()),
        ],
    ));
    sites.push(labelled(
        &capture,
        PAUSE,
        "Pause confirmed provider compute absence",
        &[("operation_id", operation)],
    ));
    sites.push(labelled(
        &capture,
        PAUSE,
        "Pause publication confirmed",
        &[("operation_id", operation)],
    ));
    sites.extend(capture.sites(
        "Phase C",
        DISPATCH,
        &[
            ("event", "terminal_applied"),
            ("sandbox_sha256", sandbox.as_str()),
        ],
    ));
    sites.push(labelled(
        &capture,
        PAUSE,
        COMPLETED,
        &[
            ("operation", "PauseSandbox"),
            ("outcome", "Some(Published)"),
        ],
    ));
    let checked = fixture.clone();
    on_setup(
        &setup,
        move || async move { paused_readback(&checked).await },
    );
    workers.verify(sites);
}

struct CancelFixture {
    client: mongodb::Client,
    database: String,
    store: Arc<MongoSandboxStore>,
    readback: Arc<MongoSandboxStore>,
    provider: Arc<PauseProvider>,
    restarted: Arc<SandboxWorker>,
    active: Sandbox,
    operation: OperationContext,
    rollback: OperationContext,
    live: Agent,
    parked: Agent,
    terminal: Vec<Agent>,
    command: AdmittedAgentCommand,
    command_wake: Arc<tokio::sync::Notify>,
    replay_proof: QuiescenceProof,
}

/// The selector up to its restarted rollback: the original Pause reaches the
/// provider absence wait and stops, R1 is recorded, and a restarted process
/// opens a new store and worker on the same database and checks the fixture
/// proofs. The restarted worker is then registered for production dispatch.
async fn cancelled_pause() -> CancelFixture {
    let PauseFixture {
        client,
        database,
        store,
        provider,
        worker,
        active,
        operation,
        live,
        terminal,
    } = admitted_pause(
        "b3_pause_cancel_stack",
        Arc::new(PauseProvider::default()),
        Arc::new(NoopFundingAdapter),
    )
    .await;
    let pausing = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let parked = store.get_agent(&live.id).await.unwrap().unwrap();
    let command = store
        .reserve_retained_reopen_fixture_command(&pausing, &parked)
        .await;
    let commands = client
        .database(&database)
        .collection::<Document>("agent_commands");
    let command_filter = doc! {"_id": command.receipt.envelope.command_id.as_str()};
    let held = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.get_str("status").unwrap(), "admitted");
    assert_eq!(
        held.get_document("wake_after_pause")
            .unwrap()
            .get_str("admission_key")
            .unwrap(),
        operation
            .keys()
            .supervisor_operation_key("wake_after_pause")
            .as_str(),
    );
    {
        let mut pending = Box::pin(retained_fixture_scope(
            &store,
            &operation,
            "fixture-version",
            worker.execute_retained_pause(&store, &operation),
        ));
        tokio::select! {
            () = provider.checking_absence.notified() => {}
            result = &mut pending => panic!("Pause returned before the provider observation: {:?}", result.err()),
        }
    }
    drop(worker);
    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        store
            .sandbox_phases("pausing")
            .mark_fencing_rollback(&operation, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let peer = mongodb::Client::with_uri_str(uri).await.unwrap();
    let command_wake = Arc::new(tokio::sync::Notify::new());
    let mut restarted_store = MongoSandboxStore::open(&peer, &database).await.unwrap();
    restarted_store.agent_command_admitted = Some(command_wake.clone());
    let readback = Arc::new(restarted_store);
    let current = readback.get_sandbox(&active.id).await.unwrap().unwrap();
    let parked = readback.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(parked.status, AgentStatus::Paused);
    let rollback = readback
        .read_admitted_sandbox_operation(
            &active.id,
            layer2_core::sandbox_shard_id(active.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let restarted = retained_worker(readback.clone(), provider.clone()).await;
    let mut stale_rollback = rollback.clone();
    stale_rollback.lease.op_fence = rollback.lease.op_fence.checked_sub(1).unwrap();
    assert!(matches!(
        readback
            .retained_transition_permit(&stale_rollback, &current, None)
            .await
            .unwrap(),
        Confirmed::StaleFence
    ));
    let provider_calls_before = provider.calls.lock().unwrap().len();
    assert!(restarted
        .fence_retained_pause_for_cancellation(&readback, &stale_rollback, &current)
        .await
        .unwrap()
        .is_none());
    assert_eq!(provider.calls.lock().unwrap().len(), provider_calls_before);
    let newer_generation = rollback.runtime_generation.checked_add(1).unwrap();
    for generation in [None, Some(newer_generation)] {
        let mut changed = current.clone();
        changed.runtime.as_mut().unwrap().provision_generation = generation;
        let rejected = retained_fixture_scope(
            &readback,
            &rollback,
            "fixture-version",
            restarted.fence_retained_pause_for_cancellation(&readback, &rollback, &changed),
        )
        .await;
        assert!(matches!(
            rejected,
            Err(layer3_adapter::AdapterError::Rejected(message))
                if message == "Op 6 original runtime changed"
        ));
        assert_eq!(provider.calls.lock().unwrap().len(), provider_calls_before);
    }
    assert_eq!(
        readback.get_sandbox(&active.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        commands.find_one(command_filter.clone()).await.unwrap(),
        Some(held.clone())
    );
    let fence_failure =
        layer3_adapter::AdapterError::Unavailable("Suspend fence unavailable".into());
    *provider.cancellation_fence_error.lock().unwrap() = Some(fence_failure.clone());
    let rejected = retained_fixture_scope(
        &readback,
        &rollback,
        "fixture-version",
        restarted.fence_retained_pause_for_cancellation(&readback, &rollback, &current),
    )
    .await;
    assert!(matches!(rejected, Err(error) if error == fence_failure));
    {
        let calls = provider.calls.lock().unwrap();
        assert_eq!(
            call_names(&calls[provider_calls_before..]),
            ["provider fence"]
        );
    }
    assert!(provider.fenced_permit.lock().unwrap().is_none());
    assert_eq!(
        readback.get_sandbox(&active.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        commands.find_one(command_filter.clone()).await.unwrap(),
        Some(held.clone())
    );
    *provider.cancellation_boot.lock().unwrap() = Some("b".repeat(32));
    assert!(retained_fixture_scope(
        &readback,
        &rollback,
        "fixture-version",
        restarted.fence_retained_pause_for_cancellation(&readback, &rollback, &current)
    )
    .await
    .is_err());
    assert_eq!(
        readback.get_sandbox(&active.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        commands.find_one(command_filter.clone()).await.unwrap(),
        Some(held.clone())
    );
    *provider.cancellation_boot.lock().unwrap() = active.runtime.as_ref().unwrap().boot_id.clone();
    provider
        .cancellation_credentials_unavailable
        .store(true, Ordering::SeqCst);
    let proof = retained_fixture_scope(
        &readback,
        &rollback,
        "fixture-version",
        restarted.fence_retained_pause_for_cancellation(&readback, &rollback, &current),
    )
    .await
    .unwrap();
    assert!(
        proof.is_none(),
        "the original boot has zero processes but credentials are unavailable"
    );
    assert_eq!(
        readback.get_sandbox(&active.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(commands.find_one(command_filter).await.unwrap(), Some(held));
    provider
        .cancellation_credentials_unavailable
        .store(false, Ordering::SeqCst);
    let replay_proof = retained_fixture_scope(
        &readback,
        &rollback,
        "fixture-version",
        restarted.fence_retained_pause_for_cancellation(&readback, &rollback, &current),
    )
    .await
    .unwrap()
    .unwrap();
    install_retained_effects(
        &restarted,
        &peer,
        &database,
        readback.clone(),
        provider.clone(),
    )
    .await;
    CancelFixture {
        client,
        database,
        store,
        readback,
        provider,
        restarted,
        active,
        operation,
        rollback,
        live,
        parked,
        terminal,
        command,
        command_wake,
        replay_proof,
    }
}

/// The selector's terminal readback after the restarted rollback, and its
/// exact replay of the cancelled-Pause publication.
async fn verify_cancelled_pause(fixture: CancelFixture) {
    let CancelFixture {
        client,
        database,
        store,
        readback,
        provider,
        restarted,
        active,
        operation,
        rollback,
        live,
        parked,
        terminal,
        command,
        command_wake,
        replay_proof,
    } = fixture;
    let restored = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(restored.status, SandboxStatus::Active);
    assert_eq!(restored.runtime, active.runtime);
    assert_eq!(restored.lifecycle.home, active.lifecycle.home);
    let ready = readback.get_agent(&live.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        live.conversation.conversation_id
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        live.conversation.runtime_generation
    );
    assert_eq!(
        ready.conversation.last_seq,
        parked.conversation.last_seq + 1
    );
    let command_id = &command.receipt.envelope.command_id;
    let released = readback.get_command(command_id).await.unwrap().unwrap();
    assert_eq!(released.status, AgentResponseStatus::Queued);
    assert_eq!(released.receipt, command.receipt);
    assert_eq!(released.queue_deadline, command.queue_deadline);
    assert_eq!(released.work, command.work);
    assert_eq!(released.revision, command.revision + 1);
    let database = client.database(&database);
    let row = database
        .collection::<Document>("agent_commands")
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "queued");
    assert!(row.get("wake_after_pause").is_none());
    tokio::time::timeout(Duration::from_secs(1), command_wake.notified())
        .await
        .expect("confirmed Pause cancellation wakes the command scheduler");
    let log = readback.agent_log(&live.id, 0, 20).await.unwrap();
    assert_eq!(log.len() as u64, live.conversation.last_seq + 2);
    // The sweep reacquires a claim whose five-second lease expired during
    // setup. Replay under the custody that the publication recorded.
    let persisted = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": active.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut swept = rollback.clone();
    swept.lease = mongodb::bson::deserialize_from_document::<ActiveOpLease>(
        persisted.get_document("op_lease").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(swept.lease.op_id, rollback.lease.op_id);
    assert_eq!(
        swept.lease.originating_fence(),
        rollback.lease.originating_fence()
    );
    eprintln!(
        "worker-stack {CANCEL} rollback fence={} swept fence={}",
        rollback.lease.op_fence, swept.lease.op_fence
    );
    assert_eq!(
        restarted
            .publish_cancelled_retained_pause(
                &readback,
                &swept,
                replay_proof,
                RollbackCause::EffectRefused,
                &restored.updated_at,
            )
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(readback.agent_log(&live.id, 0, 20).await.unwrap(), log);
    assert_eq!(
        readback.get_sandbox(&active.id).await.unwrap(),
        Some(restored)
    );
    assert_eq!(
        readback.get_command(command_id).await.unwrap(),
        Some(released)
    );
    for agent in terminal {
        assert_eq!(readback.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
    let permit = provider.fenced_permit.lock().unwrap().clone().unwrap();
    assert_eq!(
        permit.operation_id,
        operation
            .keys()
            .supervisor_operation_key("pause.suspend")
            .as_str()
    );
    assert_eq!(provider.suspend_calls.load(Ordering::SeqCst), 1);
    database.drop().await.unwrap();
}

/// After the in-flight Pause stops at R1 and the process restarts,
/// the restarted worker's scheduler sweep claims the FencingRollback
/// operation. The numbered dispatcher's Phase R proves the original runtime
/// can still serve (`fence_and_confirm` Pause arm into
/// `fence_retained_pause_for_cancellation`) and restores Active
/// (`commit_phase_r` Pause arm into `publish_cancelled_retained_pause`).
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn cancel_pause_reuses_live_runtime_after_restart_on_two_mib_workers() {
    record_environment(CANCEL);
    let setup = setup_runtime();
    let fixture = on_setup(&setup, cancelled_pause);
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    // The pre-restart Pause and fixture proofs ran on the setup runtime.
    assert!(!fixture.provider.take_calls().is_empty());
    let sweep = scheduled_sweep(fixture.restarted.clone(), CANCEL);
    let (swept, entry) = on_workers(&workers, CANCEL, sweep);
    assert_eq!(swept.unwrap(), 1);
    let provider = fixture.provider.take_calls();
    assert_eq!(
        call_names(&provider),
        ["provider fence", "provider inspect"]
    );
    let action = fixture.rollback.quiescence_key().to_string();
    let mut sites = vec![entry];
    sites.extend(provider);
    sites.push(labelled(
        &capture,
        CANCEL,
        "Rollback fence confirmed",
        &[("action_key", action.as_str()), ("cause", "EffectRefused")],
    ));
    sites.push(labelled(
        &capture,
        CANCEL,
        "Rollback publication resolved",
        &[("action_key", action.as_str()), ("terminal", "RolledBack")],
    ));
    sites.push(labelled(
        &capture,
        CANCEL,
        COMPLETED,
        &[
            ("operation", "PauseSandbox"),
            ("outcome", "Some(RolledBack)"),
        ],
    ));
    on_setup(&setup, move || verify_cancelled_pause(fixture));
    workers.verify(sites);
}
