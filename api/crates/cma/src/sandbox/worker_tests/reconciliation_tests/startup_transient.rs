use super::super::{fenced::MongoReconciliation, inventory::RetainedHomes};
use super::*;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    ConversationChannel, ConversationUpdate, HomeVolumeAttachment, HomeVolumeReceipt,
    HomeVolumeRequest, HomeVolumeStore, RuntimeObservation,
};
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc;

struct Control {
    started: AtomicUsize,
    settled: AtomicUsize,
    active: AtomicUsize,
    cancelled: AtomicUsize,
    cleanup: AtomicUsize,
    homes: AtomicUsize,
    refuse_binding_inventory: AtomicBool,
    inventory_calls: AtomicUsize,
    count: usize,
    fail: Option<usize>,
    transient: Option<&'static str>,
    sweeping: AtomicBool,
    delay: Duration,
}

impl Control {
    fn new(
        count: usize,
        fail: Option<usize>,
        transient: Option<&'static str>,
        delay: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            started: AtomicUsize::new(0),
            settled: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            cancelled: AtomicUsize::new(0),
            cleanup: AtomicUsize::new(0),
            homes: AtomicUsize::new(0),
            refuse_binding_inventory: AtomicBool::new(false),
            inventory_calls: AtomicUsize::new(0),
            count,
            fail,
            transient,
            sweeping: AtomicBool::new(false),
            delay,
        })
    }

    fn cleanup_barrier(&self) {
        assert_eq!(self.active.load(Ordering::SeqCst), 0);
        if self.sweeping.load(Ordering::SeqCst) {
            // The sweep revisits bindings; only startup cleanup is barrier-bound.
            return;
        }
        assert_eq!(self.settled.load(Ordering::SeqCst), self.count);
    }
}

struct Attempt<'a> {
    control: &'a Control,
    settled: bool,
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        self.control.active.fetch_sub(1, Ordering::SeqCst);
        if !self.settled {
            self.control.cancelled.fetch_add(1, Ordering::SeqCst);
        }
    }
}

struct Backend {
    inner: InMemoryHostedBackend,
    control: Arc<Control>,
    headroom: Option<usize>,
}

#[async_trait::async_trait]
impl HostedBackend for Backend {
    fn startup_binding_headroom(&self, _: &[RuntimeHandle]) -> Option<usize> {
        self.headroom
    }
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.control.inventory_calls.fetch_add(1, Ordering::SeqCst);
        if !self.control.refuse_binding_inventory.load(Ordering::SeqCst) {
            return self.inner.inventory().await;
        }
        Err(layer3_adapter::AdapterError::Rejected(
            "native home identity changed or disappeared".into(),
        ))
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        let index = self.control.started.fetch_add(1, Ordering::SeqCst);
        self.control.active.fetch_add(1, Ordering::SeqCst);
        let mut attempt = Attempt {
            control: &self.control,
            settled: false,
        };
        if !self.control.delay.is_zero() {
            tokio::time::sleep(self.control.delay).await;
        }
        let result = if self.control.fail == Some(index) {
            Err(match self.control.transient {
                Some(detail) => layer3_adapter::AdapterError::Unavailable(detail.into()),
                None => layer3_adapter::AdapterError::Rejected(
                    "injected startup adoption refusal".into(),
                ),
            })
        } else {
            self.inner.adopt(handle, request).await
        };
        self.control.settled.fetch_add(1, Ordering::SeqCst);
        attempt.settled = true;
        result
    }
    async fn reclaim(&self, row: &RuntimeObservation) -> layer3_adapter::Result<()> {
        self.control.cleanup_barrier();
        self.control.cleanup.fetch_add(1, Ordering::SeqCst);
        self.inner.reclaim(row).await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }
    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        authority_fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                cwd,
                settings,
                updates,
            )
            .await
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

struct Homes(Arc<Control>, Arc<RetainedHomes>);

#[async_trait::async_trait]
impl HomeVolumeStore for Homes {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        self.1.allocation_scope()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        self.0.cleanup_barrier();
        self.0.homes.fetch_add(1, Ordering::SeqCst);
        self.1.inventory().await
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("startup cannot create a home")
    }
    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        self.1.verify(home).await
    }
    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("fixture has no orphan homes")
    }
}

struct MongoTransientFixture {
    mongo: MongoReconciliation,
    reconciler: SandboxReconciler,
    control: Arc<Control>,
    authority: BTreeMap<SandboxId, Sandbox>,
    now: SystemTime,
}

impl MongoTransientFixture {
    async fn open(
        count: usize,
        headroom: Option<usize>,
        fail: Option<usize>,
        transient: Option<&'static str>,
        delay: Duration,
    ) -> Self {
        let mongo = MongoReconciliation::open().await;
        let harness = &mongo.harness;
        let base = harness.create().await;
        let now = SystemTime::now();
        let mut authority = BTreeMap::new();
        for index in 0..count {
            let mut sandbox = base.clone();
            sandbox.id = SandboxId(format!("sbx_startup_{index:03}"));
            sandbox.name = format!("startup-{index}");
            let (active, _) = mongo.bootstrap_snapshot(sandbox).await;
            mongo.seed(&active).await;
            authority.insert(active.id.clone(), active);
        }
        let mut orphan = sandbox_spec(&base, "test").unwrap();
        orphan.sandbox_id = "sbx_startup_orphan".into();
        harness.adapter.provision(&orphan).await.unwrap();
        let control = Control::new(count, fail, transient, delay);
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri = pinned_runtime_image();
        let adapter = CodexAdapter::with_backend(
            Backend {
                inner: harness.backend.clone(),
                control: control.clone(),
                headroom,
            },
            spec,
        )
        .with_home_volumes(Arc::new(Homes(control.clone(), mongo.homes.clone())));
        let reconciler = mongo.reconciler(Arc::new(adapter));
        Self {
            mongo,
            reconciler,
            control,
            authority,
            now,
        }
    }

    async fn close(self) {
        self.mongo.close().await;
    }
}

fn held(fixture: &MongoTransientFixture) -> usize {
    fixture
        .authority
        .keys()
        .filter(|id| fixture.reconciler.binding_is_held(id))
        .count()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_defers_one_unreachable_runtime_and_the_sweep_recovers_it() {
    for detail in [
        "Kubernetes runtime stream opening timed out",
        "runtime assignment timed out",
    ] {
        let fixture = MongoTransientFixture::open(
            12,
            Some(12),
            Some(2),
            Some(detail),
            Duration::from_millis(20),
        )
        .await;
        let error = fixture
            .reconciler
            .initialize(fixture.now)
            .await
            .unwrap_err();
        assert!(matches!(error, SandboxStoreError::Unavailable(message)
            if message == "startup binding observation is unavailable"));
        let started = fixture.control.started.load(Ordering::SeqCst);
        assert_eq!(fixture.control.settled.load(Ordering::SeqCst), started);
        assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
        // One deferred binding leaves every startup cleanup to the sweep.
        assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 0);
        assert_eq!(held(&fixture), 1, "{detail}");

        // Before the hold's backoff, the sweep still cleans up what is not held.
        fixture.control.sweeping.store(true, Ordering::SeqCst);
        let mut finished = false;
        for _ in 0..30 {
            if fixture.reconciler.run_due(SystemTime::now()).await.unwrap() {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(held(&fixture), 1);
        assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 1);

        // After the backoff, the sweep's fresh attempt adopts it and drops the hold.
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(31)).await;
        tokio::time::resume();
        let mut finished = false;
        for _ in 0..30 {
            if fixture.reconciler.run_due(SystemTime::now()).await.unwrap() {
                finished = true;
                break;
            }
        }
        assert!(finished);
        assert_eq!(held(&fixture), 0, "{detail}");
        fixture.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_holds_a_refused_binding_and_cleans_only_independent_orphans() {
    let fixture =
        MongoTransientFixture::open(12, Some(12), Some(2), None, Duration::from_millis(20)).await;
    fixture.reconciler.initialize(fixture.now).await.unwrap();
    assert_eq!(held(&fixture), 1);
    assert_eq!(fixture.control.settled.load(Ordering::SeqCst), 12);
    assert_eq!(fixture.control.cancelled.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 1);
    for (id, row) in &fixture.authority {
        assert_eq!(fixture.mongo.stored(id).await, *row);
    }
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn provider_inventory_failure_prevents_orphan_cleanup() {
    let fixture = MongoTransientFixture::open(1, Some(1), None, None, Duration::ZERO).await;
    fixture
        .control
        .refuse_binding_inventory
        .store(true, Ordering::SeqCst);
    let error = fixture
        .reconciler
        .initialize(fixture.now)
        .await
        .unwrap_err();
    assert!(matches!(error, SandboxStoreError::Unavailable(ref message)
        if message.ends_with("native home identity changed or disappeared")));
    assert_eq!(fixture.control.inventory_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.control.started.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.cleanup.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.control.homes.load(Ordering::SeqCst), 0);
    fixture.close().await;
}
