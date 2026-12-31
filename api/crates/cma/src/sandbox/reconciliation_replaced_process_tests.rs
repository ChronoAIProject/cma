//! Exercise retained runtime inspection and recovery through routed binding pages.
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
    StalledFirstObservation,
    Unavailable,
    Missing,
    NoStatus,
    ForeignImage,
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
        let inspected = self.inspections.fetch_add(1, Ordering::SeqCst);
        let concurrent = self.concurrent_loss.lock().unwrap().take();
        if let Some((store, loss)) = concurrent {
            assert_eq!(
                store.recover_runtime_loss(loss).await.unwrap(),
                SandboxRuntimeLossOutcome::RecoveryScheduled
            );
        }
        let (boot_id, credential_ready) = match self.report {
            Report::StalledFirstObservation if inspected == 0 => {
                return std::future::pending().await
            }
            Report::StalledFirstObservation => (RECORDED_BOOT, true),
            Report::Unavailable => {
                return Err(layer3_adapter::AdapterError::Unavailable(
                    "provider read failed".into(),
                ))
            }
            Report::Missing => return Ok(None),
            Report::NoStatus => ("", false),
            Report::ForeignImage => (RECORDED_BOOT, true),
            Report::Boot {
                boot_id,
                credential_ready,
            } => (boot_id, credential_ready),
        };
        let image = if matches!(self.report, Report::ForeignImage) {
            "foreign-image"
        } else {
            request.expected_image.as_deref().unwrap_or("image-v1")
        };
        let home_identity = request
            .spec
            .home_volume
            .as_ref()
            .unwrap()
            .identity()
            .unwrap();
        let status = (!boot_id.is_empty()).then(|| {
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
            .unwrap()
        });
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
        _retained_settings: layer3_adapter::RetainedAgentSettings,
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
        let mut next = sandbox.clone();
        let outcome = observation.apply_status(&mut next)?;
        if outcome != Publication::Published {
            return Ok(outcome);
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
    holds: Arc<dyn crate::binding_diagnostics::LocalSource>,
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
    // Hold diagnostics record only once enabled, before the first page.
    let holds = reconciler.binding_diagnostics();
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
        holds,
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

    fn hold_reasons(&self) -> Vec<HoldReason> {
        self.holds
            .sample()
            .holds
            .into_iter()
            .map(|hold| hold.reason)
            .collect()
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
    assert_eq!(fixture.wakes(), std::slice::from_ref(&row.id));
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert!(!fixture.reconciler.binding_is_held(&row.id));

    // The recorded recovery is not repeated by the next page.
    let page = fixture.page().await.unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(fixture.stored().await, recovering);
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.wakes(), [row.id]);
}

#[tokio::test]
async fn routed_binding_page_publishes_a_matching_boot_without_recovery() {
    let fixture = routed(
        recorded_active(0),
        Report::Boot {
            boot_id: RECORDED_BOOT,
            credential_ready: true,
        },
    )
    .await;
    let row = fixture.row.clone();
    let page = fixture.page().await.unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    // The publication path still owns a matching boot: already observed.
    assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.stored().await, row);
    assert!(fixture.wakes().is_empty());
    assert!(!fixture.reconciler.binding_is_held(&row.id));
}

#[tokio::test]
async fn routed_binding_page_holds_current_running_runtime_with_a_foreign_image() {
    let fixture = routed(recorded_active(0), Report::ForeignImage).await;
    let row = fixture.row.clone();
    assert!(matches!(
        fixture.page().await.unwrap(),
        StartupPage::Settled { next: None }
    ));
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.stored().await, row);
    assert!(fixture.wakes().is_empty());
    assert_eq!(fixture.hold_reasons(), [HoldReason::Raced]);
}

#[tokio::test]
async fn routed_legacy_binding_without_a_generation_is_held_without_provider_io() {
    let mut row = recorded_active(0);
    let binding = row.runtime.as_mut().unwrap();
    binding.provision_generation = None;
    binding.boot_id = None;
    row.validate().unwrap();
    let fixture = routed(row.clone(), Report::Missing).await;
    assert!(matches!(
        fixture.page().await.unwrap(),
        StartupPage::Settled { next: None }
    ));
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.stored().await, row);
    assert_eq!(fixture.hold_reasons(), [HoldReason::Refused]);
}

#[tokio::test]
async fn routed_binding_page_never_recovers_without_a_provider_status() {
    for report in [Report::Unavailable, Report::Missing, Report::NoStatus] {
        let fixture = routed(recorded_active(0), report).await;
        let row = fixture.row.clone();
        let page = fixture.page().await;
        match report {
            Report::Unavailable => assert!(
                matches!(page, Err(SandboxStoreError::Unavailable(_))),
                "{report:?}"
            ),
            _ => assert!(
                matches!(page, Ok(StartupPage::Settled { next: None })),
                "{report:?}"
            ),
        }
        assert_eq!(fixture.stored().await, row, "{report:?}");
        assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 0);
        assert!(fixture.wakes().is_empty(), "{report:?}");
        let expected = match report {
            Report::Unavailable => HoldReason::Unavailable,
            Report::Missing => HoldReason::Raced,
            _ => HoldReason::Refused,
        };
        assert_eq!(fixture.hold_reasons(), [expected], "{report:?}");
    }
}

#[tokio::test]
async fn routed_binding_page_defers_a_replaced_process_behind_a_newer_durable_write() {
    let mut row = recorded_active(0);
    // A durable write the provider read cannot have observed.
    row.updated_at = rfc3339_at(SystemTime::now() + Duration::from_secs(3_600));
    row.validate().unwrap();
    let fixture = routed(
        row.clone(),
        Report::Boot {
            boot_id: REPLACED_BOOT,
            credential_ready: false,
        },
    )
    .await;
    let page = fixture.page().await.unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    assert_eq!(fixture.stored().await, row);
    assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 0);
    assert!(fixture.wakes().is_empty());
    assert_eq!(fixture.hold_reasons(), [HoldReason::Raced]);
}

#[tokio::test]
async fn routed_binding_page_never_repeats_a_recovery_committed_after_its_read() {
    let row = recorded_active(0);
    let fixture = routed(
        row.clone(),
        Report::Boot {
            boot_id: REPLACED_BOOT,
            credential_ready: false,
        },
    )
    .await;
    // Another owner commits the same recovery after this page's lease read.
    *fixture.adapter.concurrent_loss.lock().unwrap() = Some((
        fixture.store.clone(),
        SandboxRuntimeLossRequest {
            sandbox_id: row.id.clone(),
            expected_revision: row.revision,
            expected_lease: row.operation_lease().cloned(),
            expected_runtime: row.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: rfc3339_at(SystemTime::now()),
        },
    ));
    let page = fixture.page().await.unwrap();
    assert!(matches!(page, StartupPage::Settled { next: None }));
    let recovered = fixture.stored().await;
    assert_eq!(recovered.status, SandboxStatus::Reviving);
    assert_eq!(recovered.revision, row.revision + 1);
    // This page's own loss write was Superseded: nothing was published or
    // woken, and the binding is held for a later page.
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.publisher.publications.load(Ordering::SeqCst), 0);
    assert!(fixture.wakes().is_empty());
    assert_eq!(fixture.hold_reasons(), [HoldReason::Raced]);
    // The later page leaves the single recorded recovery untouched.
    let next = fixture.page().await.unwrap();
    assert!(matches!(next, StartupPage::Settled { next: None }));
    assert_eq!(fixture.stored().await, recovered);
    assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
    assert!(fixture.wakes().is_empty());
}

#[tokio::test]
async fn routed_replacement_does_not_preempt_a_lifecycle_operation() {
    for (status, kind) in [
        (SandboxStatus::Pausing, MajorOpKind::PauseSandbox),
        (SandboxStatus::Provisioning, MajorOpKind::ProvisionSandbox),
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
    ] {
        let fixture = routed(
            recorded_active(0),
            Report::Boot {
                boot_id: REPLACED_BOOT,
                credential_ready: false,
            },
        )
        .await;
        let mut row = fixture.row.clone();
        let lease = ActiveOpLease::successor(
            row.operation_lease(),
            "operation".into(),
            kind,
            "fixture-member".into(),
            1_000,
        )
        .unwrap();
        if status == SandboxStatus::Pausing {
            row.begin_pause(row.updated_at.clone(), Some("Paused by you.".into()), lease)
                .unwrap();
        } else {
            row.status = status;
            row.revision += 1;
            row.hydrate_operation_lease(Some(lease));
            if status == SandboxStatus::Reviving {
                row.lifecycle.home_recovery =
                    Some(Box::new(layer2_core::sandbox::SandboxHomeRecovery {
                        home_identity: row
                            .lifecycle
                            .home
                            .as_ref()
                            .unwrap()
                            .attachment()
                            .unwrap()
                            .identity()
                            .unwrap(),
                        source_generation: row.lifecycle.runtime_generation_high_water,
                        resume_pause: None,
                    }));
            }
        }
        row.validate().unwrap();
        fixture
            .store
            .save_sandbox(fixture.row.revision, row.clone())
            .await
            .unwrap();
        assert!(matches!(
            fixture.page().await.unwrap(),
            StartupPage::Settled { next: None }
        ));
        assert_eq!(
            fixture.stored().await,
            row,
            "binding inspection must preserve the {status:?} operation"
        );
        assert!(
            fixture.publisher.publications.load(Ordering::SeqCst) > 0,
            "the {status:?} operation must keep authority over the bound runtime"
        );
        assert!(fixture.wakes().is_empty());
    }
}

#[tokio::test]
async fn loss_conflicts_defer_the_binding_and_allow_the_page_to_settle() {
    for error in [
        SandboxStoreError::Conflict,
        SandboxStoreError::SequenceConflict,
    ] {
        let fixture = routed(
            recorded_active(0),
            Report::Boot {
                boot_id: REPLACED_BOOT,
                credential_ready: false,
            },
        )
        .await;
        *fixture.store.loss_error.lock().unwrap() = Some(error);
        assert!(
            matches!(
                fixture.page().await,
                Ok(StartupPage::Settled { next: None })
            ),
            "one loss conflict must not fail the routed page"
        );
        assert_eq!(fixture.stored().await, fixture.row);
        assert!(fixture.wakes().is_empty());
        assert_eq!(fixture.hold_reasons(), [HoldReason::Raced]);
    }
}

#[tokio::test(start_paused = true)]
async fn provider_deadline_and_page_cancellation_preserve_the_binding_for_retry() {
    for cancel_page in [false, true] {
        let fixture = routed(recorded_active(0), Report::StalledFirstObservation).await;
        if cancel_page {
            assert!(tokio::time::timeout(Duration::from_secs(1), fixture.page())
                .await
                .is_err());
        } else {
            assert!(matches!(
                fixture.page().await,
                Err(SandboxStoreError::Unavailable(_))
            ));
        }
        assert!(fixture.reconciler.binding_is_held(&fixture.row.id));
        assert_eq!(fixture.stored().await, fixture.row);
        assert!(matches!(
            fixture.page().await.unwrap(),
            StartupPage::Settled { next: None }
        ));
        assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(matches!(
            fixture.page().await.unwrap(),
            StartupPage::Settled { next: None }
        ));
        assert_eq!(fixture.adapter.inspections.load(Ordering::SeqCst), 2);
        assert!(!fixture.reconciler.binding_is_held(&fixture.row.id));
        assert_eq!(fixture.stored().await, fixture.row);
        assert!(fixture.wakes().is_empty());
    }
}
