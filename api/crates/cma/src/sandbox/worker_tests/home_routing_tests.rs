use super::*;
use layer3_adapter::hosted::{
    HostedBackend, HostedMutation, HostedMutationReceipt, RuntimeBackends, RuntimeRoutingStore,
};
use layer3_adapter::RoutedHomeVolumes;

#[derive(Default)]
struct Routes(tokio::sync::Mutex<BTreeMap<(String, u64), bool>>);
#[async_trait::async_trait]
impl RuntimeRoutingStore for Routes {
    async fn select(
        &self,
        id: &str,
        generation: u64,
        default: bool,
    ) -> layer3_adapter::Result<bool> {
        Ok(*self
            .0
            .lock()
            .await
            .entry((id.into(), generation))
            .or_insert(default))
    }
}
struct Routed {
    local: Arc<Homes>,
    remote: Arc<Homes>,
    routes: Arc<Routes>,
    native: InMemoryHostedBackend,
    native_deletes: Arc<AtomicUsize>,
}
impl Routed {
    fn new(harness: &Harness) -> Self {
        Self {
            local: Homes::for_cluster(harness, "local"),
            remote: Homes::for_cluster(harness, "remote"),
            routes: Default::default(),
            native: Default::default(),
            native_deletes: Default::default(),
        }
    }
    fn worker(&self, harness: &Harness, native_default: bool, seed: &str) -> Arc<SandboxWorker> {
        let mut policy = home_policy();
        policy.template_name = seed.into();
        policy.template_generation = format!("{seed}-uid");
        let homes = Arc::new(
            RoutedHomeVolumes::new(
                Some((self.local.clone(), home_policy())),
                Some((self.remote.clone(), policy)),
            )
            .unwrap(),
        );
        let backend = RuntimeBackends {
            opensandbox: Some(Arc::new(harness.backend.clone())),
            agent_sandbox: Some(Arc::new(NativeMemory(
                self.native.clone(),
                self.native_deletes.clone(),
            ))),
            home_routes: Some(homes.clone()),
            allocate_agent_sandbox: native_default,
            routing: self.routes.clone(),
        };
        worker_with_adapter(
            harness,
            Arc::new(
                CodexAdapter::with_backend(backend, CodexSandboxSpec::default())
                    .with_home_volumes(homes),
            ),
            "routed-worker",
        )
    }
}

#[tokio::test]
async fn cold_native_home_is_durable_before_allocation_and_keeps_cluster_seed_after_retry() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let routed = Routed::new(&harness);
    routed.remote.lose_response.store(true, Ordering::SeqCst);
    routed
        .worker(&harness, true, "remote-seed")
        .run_one(&created.id, now)
        .await
        .unwrap();
    let interrupted = harness.stored(&created.id).await;
    let reserved = interrupted.lifecycle.home.as_ref().unwrap();
    assert!(reserved.receipt.is_none() && reserved.native_pool.is_none());
    assert_eq!(reserved.request.scope.as_ref(), Some(&routed.remote.scope));
    assert_eq!(reserved.request.policy.template_name, "remote-seed");
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 1);
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 0);
    assert!(harness.actions.snapshot().is_empty());
    let reopened = routed.worker(&harness, false, "changed-seed");
    for step in 1..6 {
        reopened
            .run_one(&created.id, now + Duration::from_secs(step * 31))
            .await
            .unwrap();
    }
    let active = harness.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.lifecycle.home.as_ref().unwrap().request,
        reserved.request
    );
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 0);
    harness
        .service
        .delete(
            &caller("owner", [Capability::DeleteOwnSandbox]),
            &created.id,
        )
        .await
        .unwrap();
    for step in 6..12 {
        reopened
            .run_one(&created.id, now + Duration::from_secs(step * 31))
            .await
            .unwrap();
    }
    assert_eq!(
        harness.stored(&created.id).await.status,
        SandboxStatus::Retired
    );
    assert!(routed.remote.inventory().await.unwrap().is_empty());
    assert!(routed.local.inventory().await.unwrap().is_empty());
}

#[tokio::test]
async fn historical_unattached_home_preserves_local_request_when_native_becomes_default() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let routed = Routed::new(&harness);
    routed.local.lose_response.store(true, Ordering::SeqCst);
    worker(&harness, routed.local.clone(), "legacy-worker")
        .run_one(&created.id, now)
        .await
        .unwrap();
    let old = harness.stored(&created.id).await.lifecycle.home.unwrap();
    assert!(old.receipt.is_none() && old.request.scope.is_none());
    let reopened = routed.worker(&harness, true, "remote-seed");
    for step in 1..6 {
        reopened
            .run_one(&created.id, now + Duration::from_secs(step * 31))
            .await
            .unwrap();
    }
    let active = harness.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.lifecycle.home.as_ref().unwrap().request, old.request);
    assert_eq!(routed.local.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(routed.remote.prepare_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        routed.routes.0.lock().await.get(&(created.id.0, 1)),
        Some(&false)
    );
}

#[derive(Clone)]
struct NativeMemory(InMemoryHostedBackend, Arc<AtomicUsize>);
impl NativeMemory {
    fn original(handle: &RuntimeHandle) -> RuntimeHandle {
        RuntimeHandle::new(
            handle
                .as_str()
                .strip_prefix("agent-sandbox:")
                .expect("native handle"),
        )
    }
    fn native(handle: RuntimeHandle) -> RuntimeHandle {
        RuntimeHandle::new(format!("agent-sandbox:{}", handle.as_str()))
    }
}
#[async_trait::async_trait]
impl HostedBackend for NativeMemory {
    async fn provision(
        &self,
        request: layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.0.provision(request).await.map(Self::native)
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::RuntimeObservation>> {
        Ok(self
            .0
            .inventory()
            .await?
            .into_iter()
            .map(|mut row| {
                row.handle = Self::native(row.handle);
                row
            })
            .collect())
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &layer3_adapter::provider::ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        Ok(self
            .0
            .adopt(&Self::original(handle), request)
            .await?
            .map(|mut row| {
                row.handle = handle.clone();
                row
            }))
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<layer3_adapter::wire::ResponseFrame> {
        self.0.exchange(&Self::original(handle), request).await
    }
    async fn teardown_retained(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.teardown(&Self::original(handle)).await
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.0.teardown(&Self::original(handle)).await
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        assert!(
            !matches!(request, HostedMutation::OpenComplete(_)),
            "fixture creates no agents"
        );
        self.0
            .exchange_mutation(&Self::original(handle), request)
            .await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retiring_historical_native_handle_cannot_delete_in_new_remote_cluster() {
    use crate::outbox::home::{tests::settle_claimed_home, HomeRelease, HomeReleaseFailure};
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use crate::sandbox::worker_tests::native_suspension_tests::RecordingRetirementProvider;
    use crate::store::outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, HomeReleaseTarget, HomeTarget, WriteDisposition,
    };
    use crate::store::MongoSandboxStore;
    use cma_service_migrations::atomic_lifecycle::{debt_key, OUTBOX_DEBTS};
    use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
    use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
    use mongodb::bson::{self, doc, DateTime, Document};

    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut original = harness.create().await;
    let at = layer2_core::now_rfc3339();
    original.status = SandboxStatus::Active;
    original.work.settle(at.clone());
    original.hydrate_operation_lease(None);
    let mut home = SandboxHome::reserve(&original.id, home_policy()).unwrap();
    assert!(home.request.scope.is_none());
    home.bind(HomeVolumeReceipt {
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-original-local-pvc".into(),
        storage_generation: "fixture-local-pvc-uid".into(),
        native_authority: None,
    })
    .unwrap();
    let original_disk = home.attachment().unwrap();
    let local = Homes::new(&harness);
    local
        .disks
        .lock()
        .unwrap()
        .insert(home.request.volume_id.clone(), original_disk.clone());
    original.runtime = Some(RuntimeBinding {
        runtime_id: "agent-sandbox:fixture-local-member:fixture-local-uid".into(),
        runtime_version: runtime_image(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: at,
    });
    original.lifecycle.runtime_generation_high_water = 1;
    original.lifecycle.home = Some(Box::new(home.clone()));
    let mut remote = original.clone();
    let provider = RecordingRetirementProvider::new(&mut remote).await;
    // Reproduce the same handle text in the replacement provider. The
    // unscoped historical Home still names a different storage allocation.
    original.runtime.as_mut().unwrap().runtime_id =
        remote.runtime.as_ref().unwrap().runtime_id.clone();
    original.validate().unwrap();
    store.create_sandbox(original.clone()).await.unwrap();

    // The convergence migration preserves the unscoped request, receipt and
    // binding together. Load that debt before sealing the new Retire operation.
    let now_ms = DateTime::now().timestamp_millis();
    let shard = sandbox_shard_id(original.id.as_str());
    let kind = CompensationDebtKind::HomeStorageRelease;
    let key = debt_key(original.id.as_str(), kind.as_str(), 1);
    database.collection::<Document>(OUTBOX_DEBTS)
        .insert_one(doc! {
            "_id": &key, "debt_key": &key, "sandbox_id": original.id.as_str(),
            "owner_id": original.owner.as_str(), "op_fence": 1_i64, "kind": kind.as_str(),
            "shard_id": i32::from(shard), "status": "pending",
            "attempts": 0_i64, "next_attempt_at_ms": now_ms, "created_at_ms": now_ms,
            "payload": {
                "legacy_home": bson::serialize_to_document(&home).unwrap(),
                "legacy_runtime": bson::serialize_to_document(original.runtime.as_ref().unwrap()).unwrap(),
                "home_pvc": &original_disk.receipt.storage_reference,
            },
        })
        .await.unwrap();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &original.id,
            owner: &original.owner,
            op_id: "fixture-historical-home-retire",
            member: "fixture-home-worker",
            now_ms,
        })
        .await
        .unwrap()
    else {
        panic!("the original Home debt must be retained by the numbered seal");
    };
    assert!(receipt.op_fence > 1);

    let same_name = remote
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(same_name.request.volume_id, original_disk.request.volume_id);
    assert!(same_name.request.scope.is_some());
    assert_ne!(same_name.receipt, original_disk.receipt);
    let native = same_name.receipt.native_authority.as_ref().unwrap();
    let authority = Arc::new(ForeignHome {
        original_debt_key: key.clone(),
        candidate: HomeReleaseTarget::Confirmed(Box::new(HomeTarget {
            allocation_id: native.claim.sandbox_name.clone().unwrap(),
            allocation_uid: native.sandbox_uid.clone(),
            home: same_name.request.clone(),
            receipt: Some(same_name.receipt),
        })),
        lookups: AtomicUsize::new(0),
    });
    let release = HomeRelease::new(provider.adapter(), authority.clone());
    let outbox = store.outbox_debts();
    let debts = outbox.due_in(&[shard], now_ms, 2).await.unwrap();
    let [debt] = debts.as_slice() else {
        panic!("expected only the inherited Home debt")
    };
    assert_eq!(debt.debt_key, key);
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-home-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("the exact migrated debt must be claimed")
    };
    assert!(matches!(
        settle_claimed_home(&release, debt, &claim, &|| true).await,
        Err(HomeReleaseFailure::Permanent(
            AttemptError::AuthorityMismatch
        )),
    ));
    assert_eq!(authority.lookups.load(Ordering::SeqCst), 1);
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::DeadLetter {
                    error: AttemptError::AuthorityMismatch
                },
                now_ms
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::DeadLetter),
    );
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    assert_eq!(
        reopened
            .publish_retirement(
                &RetireTarget {
                    sandbox_id: &original.id,
                    owner: &original.owner,
                    op_id: &receipt.op_id,
                    write_fence: receipt.op_fence,
                },
                now_ms,
                Duration::from_secs(60)
            )
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );
    let refused = reopened.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(refused.status, SandboxStatus::Retiring);
    assert_eq!(refused.runtime, original.runtime);
    assert_eq!(refused.lifecycle.home, original.lifecycle.home);
    assert!(!refused.lifecycle.home.as_ref().unwrap().released);
    assert_eq!(provider.delete_count(), 0);
    assert!(!provider.original_resources_absent());
    assert_eq!(local.inventory().await.unwrap(), [original_disk]);
    database.drop().await.unwrap();
}

struct ForeignHome {
    original_debt_key: String,
    candidate: crate::store::outbox_debts::HomeReleaseTarget,
    lookups: AtomicUsize,
}

#[async_trait::async_trait]
impl crate::outbox::home::HomeRetirementAuthority for ForeignHome {
    async fn recover_migrated(
        &self,
        debt: &crate::store::outbox_debts::DebtCandidate,
        _: &mongodb::bson::Document,
    ) -> Result<crate::outbox::home::RecoveredHome, crate::outbox::home::HomeReleaseFailure> {
        assert_eq!(debt.debt_key, self.original_debt_key);
        self.lookups.fetch_add(1, Ordering::SeqCst);
        Ok(crate::outbox::home::RecoveredHome {
            target: self.candidate.clone(),
            reservation_operation: None,
        })
    }

    async fn fence_allocator(
        &self,
        _: &crate::store::outbox_debts::DebtCandidate,
        _: &crate::store::outbox_debts::HomeReleaseTarget,
        _: &str,
        _: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), crate::outbox::home::HomeReleaseFailure> {
        panic!("foreign recovery evidence cannot authorize allocation cleanup");
    }

    async fn checkpoint_cleanup(
        &self,
        _: &crate::store::outbox_debts::ClaimToken,
        _: &str,
        _: &layer3_adapter::agent_sandbox::NativePoolCleanup,
        _: &layer3_adapter::agent_sandbox::NativePoolCleanup,
    ) -> Result<
        layer3_adapter::agent_sandbox::NativePoolCleanup,
        crate::outbox::home::HomeReleaseFailure,
    > {
        panic!("foreign recovery evidence cannot authorize a cleanup checkpoint");
    }
}
