//! Routed binding pages recover a supervisor replaced in place, through the
//! same retained-home runtime-loss transaction as the unrouted binding path.
use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use tokio::time::Instant;

const RECORDED_BOOT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const REPLACED_BOOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Clone, Copy, Debug)]
enum Report {
    Boot {
        boot_id: &'static str,
        credential_ready: bool,
    },
}

/// One retained provider runtime whose supervisor may have restarted in place.
struct RestartAdapter {
    report: Report,
    inspections: AtomicUsize,
    /// A concurrent recovery committed between the provider read and ours.
    concurrent_loss: Mutex<Option<(Arc<RaceStore>, SandboxRuntimeLossRequest)>>,
}

#[async_trait::async_trait]
impl SandboxAdapter for RestartAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        self.inspections.fetch_add(1, Ordering::SeqCst);
        let concurrent = self.concurrent_loss.lock().unwrap().take();
        if let Some((store, loss)) = concurrent {
            assert_eq!(
                store.recover_runtime_loss(loss).await.unwrap(),
                SandboxRuntimeLossOutcome::RecoveryScheduled
            );
        }
        let (boot_id, credential_ready) = match self.report {
            Report::Boot {
                boot_id,
                credential_ready,
            } => (boot_id, credential_ready),
        };
        let image = request.expected_image.as_deref().unwrap_or("image-v1");
        let home_identity = request
            .spec
            .home_volume
            .as_ref()
            .unwrap()
            .identity()
            .unwrap();
        let status = Some(
            serde_json::from_value(serde_json::json!({
                "sandbox_id": request.spec.sandbox_id,
                "generation": request.generation,
                "home_identity": home_identity,
                "boot_id": boot_id,
                "installation_ready": true,
                "credential_ready": credential_ready,
                "restore_pending": false,
                "agent_processes": 0,
            }))
            .unwrap(),
        );
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: request.spec.sandbox_id.clone(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: URL_SAFE_NO_PAD.encode(Sha256::digest(image.as_bytes())),
                spec_fingerprint: "fixture-spec".into(),
                runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status,
        }))
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("test adapter does not provision runtimes");
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("test adapter does not reconnect agents");
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("test adapter does not read resources");
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("test adapter does not tear down runtimes");
    }
}

/// Applies the production publication guards: a replaced or credential-less
/// process is never published as the bound runtime.
struct GuardedPublisher {
    store: Arc<RaceStore>,
    publications: AtomicUsize,
    wakes: Mutex<Vec<SandboxId>>,
}

#[async_trait::async_trait]
impl ScopedBindingStore for GuardedPublisher {
    async fn observed_lease(
        &self,
        _: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let current = self
            .store
            .get_sandbox(&sandbox.id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if current.revision != sandbox.revision {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(current.operation_lease().cloned())
    }

    async fn publish_binding(
        &self,
        _: &WorkScope<'_>,
        observation: BindingObservation<'_>,
    ) -> Result<Publication, SandboxStoreError> {
        self.publications.fetch_add(1, Ordering::SeqCst);
        let sandbox = observation.sandbox;
        let current = self
            .store
            .get_sandbox(&sandbox.id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if current != *sandbox {
            return Ok(Publication::Superseded);
        }
        if matches!(
            sandbox.status,
            SandboxStatus::Active | SandboxStatus::Pausing
        ) && (!observation.status.installation_ready || !observation.status.credential_ready)
        {
            return Ok(Publication::Superseded);
        }
        if !sandbox
            .runtime_process_matches(observation.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
        {
            return Ok(Publication::Superseded);
        }
        let mut next = sandbox.clone();
        next.record_runtime_boot(
            sandbox.runtime.as_ref().unwrap(),
            observation.status,
            rfc3339_at(observation.observed_at),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if next == *sandbox {
            return Ok(Publication::AlreadyObserved);
        }
        self.store.save_sandbox(sandbox.revision, next).await?;
        Ok(Publication::Published)
    }

    fn wake_sandbox(&self, id: &SandboxId) {
        self.wakes.lock().unwrap().push(id.clone());
    }
}

struct Routed {
    row: Sandbox,
    store: Arc<RaceStore>,
    adapter: Arc<RestartAdapter>,
    reconciler: SandboxReconciler,
    publisher: GuardedPublisher,
    routing: DispatchRouting,
}

/// A retained Active Sandbox whose supervisor boot was already recorded.
fn recorded_active(index: usize) -> Sandbox {
    let mut row = retained_active(index);
    row.runtime.as_mut().unwrap().boot_id = Some(RECORDED_BOOT.into());
    row.validate().unwrap();
    row
}

async fn routed(row: Sandbox, report: Report) -> Routed {
    let store = Arc::new(RaceStore::default());
    store.create_sandbox(row.clone()).await.unwrap();
    let adapter = Arc::new(RestartAdapter {
        report,
        inspections: AtomicUsize::new(0),
        concurrent_loss: Mutex::new(None),
    });
    let reconciler = SandboxReconciler::new(
        store.clone(),
        adapter.clone(),
        Arc::new(SandboxPolicy::default()),
        "test".into(),
    );
    let publisher = GuardedPublisher {
        store: store.clone(),
        publications: AtomicUsize::new(0),
        wakes: Mutex::default(),
    };
    Routed {
        row,
        store,
        adapter,
        reconciler,
        publisher,
        routing: DispatchRouting::fixture(),
    }
}

impl Routed {
    async fn page(&self) -> Result<StartupPage, SandboxStoreError> {
        let view = self.routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let (_stop, shutdown) = watch::channel(false);
        self.reconciler
            .recover_binding_page(&self.routing, &scope, None, &self.publisher, &shutdown)
            .await
    }

    async fn stored(&self) -> Sandbox {
        self.store.get_sandbox(&self.row.id).await.unwrap().unwrap()
    }

    fn wakes(&self) -> Vec<SandboxId> {
        self.publisher.wakes.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn routed_binding_page_schedules_recovery_for_a_replaced_runtime_process() {
    let fixture = routed(
        recorded_active(0),
        Report::Boot {
            boot_id: REPLACED_BOOT,
            credential_ready: false,
        },
    )
    .await;
    let row = fixture.row.clone();
    let before = SystemTime::now();
    let page = fixture.page().await.unwrap();
    let after = SystemTime::now();
    assert!(matches!(page, StartupPage::Settled { next: None }));

    let recovering = fixture.stored().await;
    assert_eq!(
        recovering.status,
        SandboxStatus::Reviving,
        "replaced runtime process stays Active: the routed binding page scheduled no recovery"
    );
    assert!(recovering.runtime.is_none());
    assert_eq!(recovering.retained_runtime_binding(), row.runtime.as_ref());
    assert_eq!(recovering.lifecycle.home, row.lifecycle.home);
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert!((rfc3339_at(before)..=rfc3339_at(after)).contains(&interruption.detected_at));
    assert_eq!(
        recovering.in_flight_operation().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.wakes(), [row.id.clone()]);
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert!(!fixture.reconciler.binding_is_held(&row.id));

    // The recorded recovery is not repeated by the next page.
    let page = fixture.page().await.unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(fixture.stored().await, recovering);
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.wakes(), [row.id]);
}
