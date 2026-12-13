use super::*;
use layer2_core::sandbox::{store::SandboxStore, SandboxHome};
use layer3_adapter::agent_sandbox::*;
use layer3_adapter::hosted::{HostedBackend, HostedMutation};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
};

#[path = "native_pool_test_backend.rs"]
mod backend;
use backend::Backend;
#[path = "native_pool_outbox_fixture.rs"]
mod outbox_fixture;

#[path = "native_prepared_tests.rs"]
mod native_prepared_tests;
#[path = "native_prepared_finality_fixture.rs"]
pub(super) mod prepared_finality;
pub(super) use native_prepared_tests::assert_prepared_terminal_transactions;

pub(super) const NATIVE_POOL_FIXTURE_IMAGE: &str = "registry.example/runtime@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub(super) struct Pools {
    store: Arc<dyn SandboxStore>,
    claim: Mutex<Option<NativePoolClaim>>,
    disk: Mutex<Option<HomeVolumeAttachment>>,
    outbox_debt: std::sync::OnceLock<outbox_fixture::HomeDebt>,
    failures: Mutex<VecDeque<&'static str>>,
    calls: Mutex<Vec<&'static str>>,
    released_idle_handles: Mutex<Vec<RuntimeHandle>>,
    released_selections: Option<Mutex<Vec<String>>>,
    delay_claim: AtomicBool,
    delay_claim_reply: AtomicBool,
    claim_creations: std::sync::atomic::AtomicUsize,
    pending_claim: AtomicBool,
    stall_observe: AtomicBool,
    observe_error: Mutex<Option<AdapterError>>,
    adopt_error: Mutex<Option<AdapterError>>,
    observation: cadence::ObservationTrace,
    observed: Notify,
    entered: Notify,
    resume: Notify,
    pub(super) prepared: prepared_finality::PreparedClaimFixture,
}

fn unavailable() -> AdapterError {
    AdapterError::Unavailable("fixture response lost".into())
}

impl Pools {
    pub(super) fn fail_next(&self, operation: &'static str) {
        self.failures.lock().unwrap().push_back(operation);
    }

    pub(super) fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    async fn home(&self, request: &HomeVolumeRequest) -> SandboxHome {
        self.store
            .get_sandbox(&SandboxId(request.sandbox_id.clone()))
            .await
            .unwrap()
            .unwrap()
            .lifecycle
            .home
            .as_deref()
            .unwrap()
            .clone()
    }
    fn take_failure(&self, operation: &'static str) -> bool {
        let mut failures = self.failures.lock().unwrap();
        if failures.front() == Some(&operation) {
            failures.pop_front();
            true
        } else {
            false
        }
    }

    fn lose(&self, operation: &'static str) -> layer3_adapter::Result<()> {
        self.calls.lock().unwrap().push(operation);
        if self.take_failure(operation) {
            Err(unavailable())
        } else {
            Ok(())
        }
    }

    pub(super) fn binding(home: &HomeVolumeRequest) -> NativePoolBinding {
        NativePoolBinding {
            spec: NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: layer3_adapter::RuntimeImage {
                    uri: NATIVE_POOL_FIXTURE_IMAGE.into(),
                    labels: BTreeMap::from([
                        (layer3_adapter::RUNTIME_CONTRACT_LABEL.into(), "4".into()),
                        ("dev.chrono.cma.runtime-bootstrap".into(), "1".into()),
                        ("dev.chrono.cma.home-layout".into(), "2".into()),
                    ]),
                },
                cpu_millis: 1000,
                memory_mib: 2048,
                home: home.policy.clone(),
            },
            pod_policy: NativePoolPodPolicy {
                runtime_class: None,
                service_account: "runtime".into(),
                image_pull_secrets: vec![],
                template_network_policy: None,
                fs_group_change_policy: None,
            },
            name: "pool".into(),
            uid: "pool-uid".into(),
            template_name: "template".into(),
            template_uid: "template-uid".into(),
            config_sha256: "a".repeat(64),
        }
    }
}

#[async_trait::async_trait]
impl NativePoolControl for Pools {
    async fn finalize_prepared_claim(
        &self,
        rollback: &layer3_adapter::create_allocation::CreateAllocationRollback,
        member: &NativePoolMember,
        journal: &dyn layer3_adapter::create_allocation::PreparedClaimRollbackJournal,
    ) -> layer3_adapter::Result<Option<layer3_adapter::create_allocation::CreateAllocationFinality>>
    {
        self.prepared.finalize(rollback, member, journal).await
    }
    async fn inventory_claims(&self) -> layer3_adapter::Result<Vec<NativePoolClaim>> {
        Ok(self.claim.lock().unwrap().iter().cloned().collect())
    }
    async fn reclaim_claim(&self, claim: &NativePoolClaim) -> layer3_adapter::Result<()> {
        let id = SandboxId(claim.request.home.sandbox_id.clone());
        assert!(self.store.get_sandbox(&id).await.unwrap().is_none());
        assert_eq!(self.claim.lock().unwrap().as_ref(), Some(claim));
        *self.claim.lock().unwrap() = None;
        self.lose("reclaim")
    }
    async fn cleanup_retained_home(&self, _: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert!(self.claim.lock().unwrap().is_none());
        self.lose("retained")
    }
    fn plan(&self, _: &NativePoolSpec) -> layer3_adapter::Result<NativePoolConfiguration> {
        Err(unavailable())
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        Err(unavailable())
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<NativePoolStatus>> {
        Ok(vec![])
    }
    async fn resize(
        &self,
        _: &NativePoolBinding,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        Err(unavailable())
    }
    async fn claim(
        &self,
        request: &NativePoolClaimRequest,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        assert_eq!(
            self.home(&request.home)
                .await
                .native_pool
                .as_ref()
                .unwrap()
                .request,
            *request,
            "persist selection and claim request before Kubernetes creation"
        );
        if self.delay_claim.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        let claim = {
            let mut stored = self.claim.lock().unwrap();
            stored
                .get_or_insert_with(|| {
                    self.claim_creations.fetch_add(1, Ordering::SeqCst);
                    NativePoolClaim {
                        request: request.clone(),
                        name: "claim".into(),
                        uid: "claim-uid".into(),
                        resource_version: "1".into(),
                        sandbox_name: None,
                    }
                })
                .clone()
        };
        assert_eq!(claim.request, *request);
        self.lose("claim")?;
        if self.delay_claim_reply.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        Ok(claim)
    }
    async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        let expected =
            layer2_core::DeterministicKeyTree::runtime_allocation_name(&request.home.sandbox_id);
        assert_eq!(allocation_key, expected);
        self.claim(request).await
    }
    async fn observe_claim(
        &self,
        original: &NativePoolClaim,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        // Capture server state before response latency; a later assignment
        // requires another observation rather than changing an in-flight reply.
        let pending = self.pending_claim.load(Ordering::SeqCst);
        let _read = self.observation.start(pending);
        self.observation.respond().await;
        if self.stall_observe.load(Ordering::SeqCst) {
            return std::future::pending().await;
        }
        assert_eq!(
            self.home(&original.request.home)
                .await
                .native_pool
                .as_ref()
                .unwrap()
                .claim
                .as_ref(),
            Some(original)
        );
        let mut claim = original.clone();
        if !pending {
            claim.sandbox_name = Some("warm-member".into());
        }
        *self.claim.lock().unwrap() = Some(claim.clone());
        self.lose("observe")?;
        self.observed.notify_one();
        if let Some(error) = self.observe_error.lock().unwrap().take() {
            return Err(error);
        }
        Ok(claim)
    }
    async fn adopt_home(
        &self,
        original: &NativePoolClaim,
    ) -> layer3_adapter::Result<HomeVolumeAttachment> {
        assert_eq!(
            self.home(&original.request.home)
                .await
                .native_pool
                .as_ref()
                .unwrap()
                .claim
                .as_ref(),
            Some(original),
            "persist assigned Sandbox before physical adoption"
        );
        assert!(original.sandbox_name.is_some());
        if let Some(error) = self.adopt_error.lock().unwrap().take() {
            return Err(error);
        }
        let disk = attachment_for_claim(original);
        *self.disk.lock().unwrap() = Some(disk.clone());
        self.lose("adopt")?;
        Ok(disk)
    }
    async fn plan_cleanup(
        &self,
        original: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        if self.outbox_debt.get().is_some() {
            return self.plan_outbox_cleanup(original);
        }
        let mut next = original.clone();
        if let Some(claim) = self.claim.lock().unwrap().clone() {
            assert_eq!(claim.request, original.request);
            next.claim = Some(claim);
        }
        if next
            .claim
            .as_ref()
            .is_some_and(|claim| claim.sandbox_name.is_some())
        {
            next.members = vec![NativePoolMember {
                pvc_uid: None,
                name: "warm-member".into(),
                uid: "member-uid".into(),
            }];
        }
        Ok(next)
    }
    async fn cleanup(&self, original: &NativePoolCleanup) -> layer3_adapter::Result<()> {
        if let Some(debt) = self.outbox_debt.get() {
            return self.clean_checkpointed_home(debt, original).await;
        }
        assert_eq!(
            self.home(&original.request.home)
                .await
                .native_pool
                .as_ref()
                .unwrap()
                .cleanup
                .as_ref(),
            Some(original),
            "persist recovered claim/member before deletion"
        );
        *self.claim.lock().unwrap() = None;
        self.lose("cleanup")
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for Pools {
    async fn confirm_allocation_absent(
        &self,
        home: &HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        let debt = self.outbox_debt.get().ok_or_else(|| {
            AdapterError::Unsupported("exact allocation absence is unavailable".into())
        })?;
        self.confirm_checkpointed_home_absent(debt, home).await
    }

    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        Some(
            layer3_adapter::HomeVolumeScope::from_authority(
                "kubernetes-pvc-v1",
                &["remote", "runtime", "deployment"],
            )
            .unwrap(),
        )
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(self.disk.lock().unwrap().iter().cloned().collect())
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("native reservation cannot allocate ordinary PVC")
    }
    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(
            self.home(&home.request).await.attachment().as_ref(),
            Some(home),
            "persist home before mounting/credentials"
        );
        assert_eq!(self.disk.lock().unwrap().as_ref(), Some(home));
        Ok(())
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        assert!(
            self.home(request)
                .await
                .native_pool
                .as_ref()
                .unwrap()
                .cleaned
        );
        assert!(self.claim.lock().unwrap().is_none());
        *self.disk.lock().unwrap() = None;
        self.lose("remove")
    }
}

fn attachment_for_claim(original: &NativePoolClaim) -> HomeVolumeAttachment {
    HomeVolumeAttachment {
        request: original.request.home.clone(),
        receipt: HomeVolumeReceipt {
            native_authority: original.request.home.policy.is_native_vct().then(|| {
                Box::new(NativePoolHomeOrigin {
                    claim: original.clone(),
                    sandbox_uid: "member-uid".into(),
                    pvc_uid: "pvc-uid".into(),
                })
            }),
            volume_id: original.request.home.volume_id.clone(),
            request_sha256: original.request.home.computed_sha256(),
            storage_reference: "home-warm-member".into(),
            storage_generation: "pvc-uid".into(),
        },
    }
}

fn worker(harness: &Harness, pools: Arc<Pools>) -> Arc<SandboxWorker> {
    let config = SandboxWorkerConfig::new(
        "native-test",
        "test",
        runtime_image(),
        harness.policy.clone(),
    );
    worker_with_config(harness, pools, config)
}

fn worker_with_config(
    harness: &Harness,
    pools: Arc<Pools>,
    mut config: SandboxWorkerConfig,
) -> Arc<SandboxWorker> {
    config
        .home_policy
        .get_or_insert_with(home_tests::home_policy);
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            Backend {
                pools: pools.clone(),
                backend: harness.backend.clone(),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(pools),
    );
    SandboxWorker::new(
        SandboxWorkerDependencies {
            store: harness.store.clone(),
            adapter,
            credentials: harness.credentials.clone(),
            workspaces: Arc::new(WorkspaceRecorder {
                actions: harness.actions.clone(),
            }),
            registry: harness.registry.clone(),
        },
        config,
    )
}

pub(super) fn pools(harness: &Harness, failures: &[&'static str]) -> Arc<Pools> {
    pools_with_store(harness.store.clone(), failures)
}

pub(super) fn pools_with_store(
    store: Arc<dyn SandboxStore>,
    failures: &[&'static str],
) -> Arc<Pools> {
    Arc::new(Pools {
        store,
        claim: Mutex::new(None),
        disk: Mutex::new(None),
        outbox_debt: std::sync::OnceLock::new(),
        failures: Mutex::new(failures.iter().copied().collect()),
        calls: Mutex::new(vec![]),
        released_idle_handles: Mutex::new(vec![]),
        released_selections: None,
        delay_claim: AtomicBool::new(false),
        delay_claim_reply: AtomicBool::new(false),
        claim_creations: std::sync::atomic::AtomicUsize::new(0),
        pending_claim: AtomicBool::new(false),
        stall_observe: AtomicBool::new(false),
        observe_error: Mutex::new(None),
        adopt_error: Mutex::new(None),
        observation: Default::default(),
        observed: Notify::new(),
        entered: Notify::new(),
        resume: Notify::new(),
        prepared: Default::default(),
    })
}

#[path = "native_home_admission_conflict_tests.rs"]
mod admission_conflict;
#[path = "native_claim_assignment_tests.rs"]
mod assignment;
#[path = "native_claim_cadence_tests.rs"]
mod cadence;
#[path = "native_pool_lifecycle_tests.rs"]
mod lifecycle;
#[path = "native_pool_release_admission_tests.rs"]
mod release_admission;
#[path = "native_home_routing_tests.rs"]
mod routing;
