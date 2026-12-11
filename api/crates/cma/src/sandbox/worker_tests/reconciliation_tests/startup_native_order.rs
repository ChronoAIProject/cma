//! Native proof and durable fencing inside the production concurrent startup barrier.
//! Registered below binding_authority_tests to share its real Kubernetes fixture once.
use super::*;
use crate::sandbox::reconciliation::ReconciliationStore;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{
    Page, PageRequest, SandboxInactivityPauseRequest, SandboxMaintenanceOutcome,
    SandboxMaintenanceStore, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
    SandboxRuntimeLossRequest, SandboxStore,
};
use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
use layer3_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxConfig, NativeFsGroupChangePolicy, NativeHomeVolumes,
};
use layer3_adapter::hosted::AgentSandboxBackend;
use mongodb::{Client, Database};
use std::sync::atomic::AtomicBool;
use tokio::sync::Semaphore;

#[path = "startup_native_order_backend.rs"]
mod backend;
#[path = "startup_native_order_store.rs"]
mod store;

struct Control {
    api: Arc<Mutex<api::ApiState>>,
    status_gate: Semaphore,
    status_entered: Notify,
    hold_next_home_check: AtomicBool,
    home_check_gate: Semaphore,
    home_check_entered: Notify,
    other_gate: Semaphore,
    other_entered: Notify,
    other_started: AtomicUsize,
    other_settled: AtomicUsize,
    other_active: AtomicUsize,
    background_sweep: AtomicBool,
    cancelled: AtomicUsize,
    cleanup: AtomicUsize,
    fenced: Notify,
    refuse_status: bool,
}
impl Control {
    fn new(api: Arc<Mutex<api::ApiState>>, refuse_status: bool) -> Arc<Self> {
        Arc::new(Self {
            api,
            status_gate: Semaphore::new(0),
            status_entered: Notify::new(),
            hold_next_home_check: AtomicBool::new(false),
            home_check_gate: Semaphore::new(0),
            home_check_entered: Notify::new(),
            other_gate: Semaphore::new(0),
            other_entered: Notify::new(),
            other_started: AtomicUsize::new(0),
            other_settled: AtomicUsize::new(0),
            other_active: AtomicUsize::new(0),
            background_sweep: AtomicBool::new(false),
            cancelled: AtomicUsize::new(0),
            cleanup: AtomicUsize::new(0),
            fenced: Notify::new(),
            refuse_status,
        })
    }
    fn record(&self, event: &str, id: &str) {
        self.api
            .lock()
            .unwrap()
            .calls
            .push((event.into(), id.into()));
    }
    async fn siblings_started(&self, expected: usize) {
        while self.other_started.load(Ordering::SeqCst) < expected {
            self.other_entered.notified().await;
        }
        assert_eq!(self.other_started.load(Ordering::SeqCst), expected);
    }
    fn assert_no_cleanup(&self) {
        assert_eq!(self.cleanup.load(Ordering::SeqCst), 0);
        assert!(!self
            .api
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(kind, _)| kind == "HOME_PHASE"));
    }
    fn assert_retained_cleanup(&self, id: &SandboxId) {
        self.assert_siblings_settled();
        let api = self.api.lock().unwrap();
        assert!(api.calls.iter().any(|(kind, _)| kind == "HOME_PHASE"));
        assert!(!api.calls.iter().any(|(kind, resource)| kind == "DELETE"
            || (kind == "ORPHAN_PHASE" && resource == id.as_str())));
    }

    fn assert_siblings_settled(&self) {
        let settled = self.other_settled.load(Ordering::SeqCst);
        if self.background_sweep.load(Ordering::SeqCst) {
            assert!(settled >= 8);
        } else {
            assert_eq!(settled, 8);
        }
        assert_eq!(self.other_active.load(Ordering::SeqCst), 0);
    }
}

include!("startup_native_order_fixture.rs");

struct ObservedMongoStore {
    inner: MongoSandboxStore,
    database: Database,
    control: Arc<Control>,
    native: SandboxId,
}

impl ObservedMongoStore {
    async fn open(native: SandboxId, control: Arc<Control>) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let client = Client::with_uri_str(uri).await.unwrap();
        let database =
            client.database(&format!("cma_b6_startup_{}", uuid::Uuid::new_v4().simple()));
        let inner = MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap();
        Self {
            inner,
            database,
            control,
            native,
        }
    }
}

#[async_trait::async_trait]
impl SandboxStore for ObservedMongoStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }

    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        if *id == self.native
            && self
                .control
                .api
                .lock()
                .unwrap()
                .calls
                .iter()
                .any(|(kind, _)| kind == "STATUS_RETURN")
        {
            self.control.record("DURABLE_READ", id.as_str());
            self.control.fenced.notify_one();
        }
        self.inner.get_sandbox(id).await
    }

    async fn save_sandbox(&self, revision: u64, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        if sandbox.id == self.native {
            self.control.record("DURABLE_CAS", sandbox.id.as_str());
            self.control.fenced.notify_one();
        }
        self.inner.save_sandbox(revision, sandbox).await
    }

    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for ObservedMongoStore {
    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<layer2_core::sandbox::store::ReconciliationSandbox, SandboxStoreError> {
        if *id == self.native && self.control.cleanup.load(Ordering::SeqCst) == 0 {
            self.control.record("DURABLE_READ", id.as_str());
            self.control.fenced.notify_one();
        }
        self.inner.reconciliation_sandbox(id).await
    }

    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.sandbox_runtime_authority(page).await
    }

    async fn recover_runtime_loss(
        &self,
        request: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        self.inner.recover_runtime_loss(request).await
    }

    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        runtime_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.control.assert_siblings_settled();
        self.control.cleanup.fetch_add(1, Ordering::SeqCst);
        self.control.record("ORPHAN_PHASE", id.as_str());
        self.inner
            .unowned_runtime_authority(id, generation, runtime_id)
            .await
    }
}

#[async_trait::async_trait]
impl SandboxMaintenanceStore for ObservedMongoStore {
    async fn sandbox_maintenance_candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<SandboxId>, SandboxStoreError> {
        assert!(self.control.background_sweep.load(Ordering::SeqCst));
        self.inner.sandbox_maintenance_candidates(page).await
    }

    async fn schedule_inactivity_pause(
        &self,
        request: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.inner.schedule_inactivity_pause(request).await
    }

    async fn preview_inactivity_pause(
        &self,
        request: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.inner.preview_inactivity_pause(request).await
    }

    async fn set_sandbox_always_on(
        &self,
        id: SandboxId,
        revision: u64,
        always_on: bool,
    ) -> Result<Sandbox, SandboxStoreError> {
        self.inner
            .set_sandbox_always_on(id, revision, always_on)
            .await
    }

    async fn schedule_image_rotation(
        &self,
        request: layer2_core::sandbox::store::SandboxImageRotationRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        self.inner.schedule_image_rotation(request).await
    }
}

// Native provider setup and Mongo reconciliation both keep large debug futures
// alive. Build and drive those futures on a thread with room for both fixtures.
fn run_native_startup_test<F>(test: impl FnOnce() -> F + Send + 'static)
where
    F: std::future::Future<Output = ()>,
{
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(test());
        })
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

// Timeouts bound a broken fixture; every ordering decision uses a gate/event.
async fn until<T>(
    startup: &mut std::pin::Pin<&mut impl std::future::Future<Output = T>>,
    signal: impl std::future::Future<Output = ()>,
) {
    tokio::select! {
        biased;
        _ = signal => {},
        _ = startup => panic!("startup returned while a required operation was held"),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("startup boundary was not reached"),
    }
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn startup_native_proof_status_and_durable_fence_keep_order_with_held_siblings() {
    run_native_startup_test(|| async {
        for record_boot in [false, true] {
            let fixture = FencedNativeStartup::open(record_boot, false, None).await;
            let startup = fixture.reconciler.initialize(fixture.now);
            tokio::pin!(startup);
            until(&mut startup, fixture.control.status_entered.notified()).await;
            until(&mut startup, fixture.control.siblings_started(7)).await;
            fixture.control.assert_no_cleanup();
            fixture.control.status_gate.add_permits(1);
            until(&mut startup, fixture.control.fenced.notified()).await;
            until(&mut startup, fixture.control.siblings_started(8)).await;
            fixture.control.assert_no_cleanup();
            fixture.assert_native_order(if record_boot {
                "DURABLE_CAS"
            } else {
                "DURABLE_READ"
            });
            let stored = fixture
                .store
                .inner
                .get_sandbox(&fixture.original.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                stored.revision,
                fixture.original.revision + u64::from(record_boot)
            );
            assert_eq!(
                stored.runtime.as_ref().unwrap().boot_id.as_deref(),
                Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            );
            fixture.control.other_gate.add_permits(8);
            tokio::time::timeout(Duration::from_secs(10), startup)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(fixture.control.other_settled.load(Ordering::SeqCst), 8);
            assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
            assert!(fixture.control.cleanup.load(Ordering::SeqCst) > 0);
            assert!(fixture
                .control
                .api
                .lock()
                .unwrap()
                .calls
                .iter()
                .any(|(kind, _)| kind == "HOME_PHASE"));
            fixture.drop_database().await;
        }
    });
}

#[path = "startup_native_pool_drift.rs"]
mod pool_drift;

#[path = "startup_admitted_spec.rs"]
mod admitted_spec;

#[path = "startup_native_conflict.rs"]
mod conflicts;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn startup_native_false_is_nonfatal_and_defers_cleanup_with_a_binding_hold() {
    run_native_startup_test(|| async {
        let fixture = FencedNativeStartup::open(false, true, None).await;
        let startup = fixture.reconciler.initialize(fixture.now);
        tokio::pin!(startup);
        until(&mut startup, fixture.control.status_entered.notified()).await;
        until(&mut startup, fixture.control.siblings_started(7)).await;
        fixture.control.status_gate.add_permits(1);
        until(&mut startup, fixture.control.siblings_started(8)).await;
        fixture.control.assert_no_cleanup();
        {
            let api = fixture.control.api.lock().unwrap();
            assert_eq!(
                api.calls
                    .iter()
                    .filter(|(kind, _)| kind == "STATUS_RETURN")
                    .count(),
                1
            );
            assert!(!api.calls.iter().any(|(kind, _)| kind == "DURABLE_CAS"));
        }
        assert_eq!(
            fixture
                .store
                .inner
                .get_sandbox(&fixture.original.id)
                .await
                .unwrap(),
            Some(fixture.original.clone())
        );
        fixture.control.other_gate.add_permits(8);
        tokio::time::timeout(Duration::from_secs(10), startup)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fixture.control.other_settled.load(Ordering::SeqCst), 8);
        assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
        fixture
            .control
            .assert_retained_cleanup(&fixture.original.id);
        assert!(fixture.reconciler.binding_is_held(&fixture.original.id));
        assert_eq!(
            fixture
                .store
                .inner
                .get_sandbox(&fixture.original.id)
                .await
                .unwrap(),
            Some(fixture.original.clone())
        );
        fixture.drop_database().await;
    });
}
