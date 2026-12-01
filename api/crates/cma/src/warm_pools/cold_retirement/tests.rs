use super::*;
use crate::store::{
    native_cold_pool_retirements::tests::{
        binding, change_released_home_receipt_claim, released_native_home,
    },
    released_runtimes::MongoReleasedRuntimes,
};
use layer2_core::{
    agent_ownership::{Member, OwnershipStore, DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION},
    released_runtime::{ReleasedLane, ReleasedLaneRecord},
};
use layer3_adapter::agent_sandbox::{
    ColdPoolHold, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolSpec, NativePoolStatus,
};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const SWEEP_MEMBER: &str = "fixture-member";

async fn register_sweep_member(database: &Database) {
    crate::store::agent_ownership::MongoAgentOwnership::open(database.client(), database.name())
        .await
        .unwrap()
        .register(Member {
            instance_id: SWEEP_MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture-member:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        })
        .await
        .unwrap();
}

struct Provider {
    database: Database,
    after_mark: AfterMark,
    marks: Arc<AtomicUsize>,
    removals: Arc<AtomicUsize>,
    revoke_after_pool: Option<HomeVolumeScope>,
    template_removals: Arc<AtomicUsize>,
    inventory: Vec<NativePoolStatus>,
    discoveries: Arc<std::sync::Mutex<Vec<NativePoolBinding>>>,
    discovery_only: bool,
}

enum AfterMark {
    None,
    Target,
    ReleasedHome(Document),
}

impl Provider {
    fn new(database: Database) -> Self {
        Self {
            database,
            after_mark: AfterMark::None,
            marks: Arc::default(),
            removals: Arc::default(),
            revoke_after_pool: None,
            template_removals: Arc::default(),
            inventory: Vec::new(),
            discoveries: Arc::default(),
            discovery_only: false,
        }
    }
}

#[async_trait::async_trait]
impl NativePoolControl for Provider {
    async fn cold_pool_discovery(
        &self,
        bindings: &[NativePoolBinding],
        _: i64,
    ) -> layer3_adapter::Result<Vec<Option<ColdPoolHold>>> {
        self.discoveries.lock().unwrap().extend_from_slice(bindings);
        Ok(vec![None; bindings.len()])
    }

    async fn cold_pool_hold(
        &self,
        _: &NativePoolBinding,
        _: i64,
        _: bool,
    ) -> layer3_adapter::Result<Option<ColdPoolHold>> {
        Ok(None)
    }

    async fn begin_cold_retirement(
        &self,
        binding: &NativePoolBinding,
        _: i64,
        guard: &dyn ColdPoolMutationGuard,
    ) -> layer3_adapter::Result<bool> {
        assert!(
            !self.discovery_only,
            "fixed-pin sweep dispatched a pool mark"
        );
        if !guard.allows(binding).await? {
            return Ok(false);
        }
        self.marks.fetch_add(1, Ordering::Relaxed);
        match &self.after_mark {
            AfterMark::None => (),
            AfterMark::Target => {
                self.database.collection::<Document>("native_warm_pool_targets")
                .insert_one(doc! {
                    "_id":"late-zero", "plan":{"deployment":"test","config_sha256":&binding.config_sha256},
                    "target_replicas":0, "binding":{"uid":&binding.uid}
                }).await.unwrap();
            }
            AfterMark::ReleasedHome(sandbox) => {
                let updated = self
                    .database
                    .collection::<Document>("sandboxes")
                    .replace_one(doc! {"_id": sandbox["_id"].clone()}, sandbox.clone())
                    .await
                    .unwrap();
                assert_eq!(updated.matched_count, 1);
            }
        }
        Ok(true)
    }

    async fn retire_cold_pool_outcome(
        &self,
        binding: &NativePoolBinding,
        guard: &dyn ColdPoolMutationGuard,
    ) -> layer3_adapter::Result<NativePoolRetirement> {
        assert!(
            !self.discovery_only,
            "fixed-pin sweep dispatched a definition delete"
        );
        if !guard.allows(binding).await? {
            return Ok(NativePoolRetirement::PendingDrain);
        }
        self.removals.fetch_add(1, Ordering::Relaxed);
        if let Some(scope) = &self.revoke_after_pool {
            authorize(&self.database, scope, doc! {"mode":"discovery"}).await;
        }
        if !guard.allows(binding).await? {
            return Ok(NativePoolRetirement::PendingDrain);
        }
        self.template_removals.fetch_add(1, Ordering::Relaxed);
        Ok(NativePoolRetirement::Removed)
    }

    fn plan(&self, _: &NativePoolSpec) -> layer3_adapter::Result<NativePoolConfiguration> {
        unreachable!()
    }
    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!()
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<NativePoolStatus>> {
        Ok(self.inventory.clone())
    }
    async fn resize(
        &self,
        _: &NativePoolBinding,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        unreachable!()
    }
    async fn claim(&self, _: &NativePoolClaimRequest) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn observe_claim(&self, _: &NativePoolClaim) -> layer3_adapter::Result<NativePoolClaim> {
        unreachable!()
    }
    async fn adopt_home(
        &self,
        _: &NativePoolClaim,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeAttachment> {
        unreachable!()
    }
    async fn plan_cleanup(
        &self,
        _: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        unreachable!()
    }
    async fn cleanup(&self, _: &NativePoolCleanup) -> layer3_adapter::Result<()> {
        unreachable!()
    }
}

async fn worker(database: &Database) -> Worker {
    let lanes = MongoReleasedRuntimes::open(database, "test");
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    for lane in [ReleasedLane::Agent, ReleasedLane::Machine] {
        let release =
            ReleasedLaneRecord::bootstrap(lane, image.clone(), "2025-01-01T00:00:00Z").unwrap();
        lanes.bootstrap(release).await.unwrap();
    }
    let scope = HomeVolumeScope::from_authority("fixture", &["test"]).unwrap();
    Worker {
        store: MongoColdPoolRetirements::open(database, "test"),
        canaries: Catalog::default(),
        mutation_scope: Some(scope),
        fixed_release: None,
    }
}

async fn authorize(database: &Database, scope: &HomeVolumeScope, authorization: Document) {
    let rows = cma_am_mongo_primitives::majority_collection::<Document>(
        database,
        "native_cold_pool_retirements",
    );
    rows.update_one(
        doc! {"_id":{"mutation_scope": mongodb::bson::serialize_to_bson(scope).unwrap()}},
        doc! {"$set":{"document_schema_version":1_i64,"authorization":authorization,"collector_principal":"fixture-collector","journal_deployment":"test"},"$inc":{"authorization_epoch":1_i64}},
    )
    .upsert(true)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_sweep_counts_both_missing_lanes_without_double_counting_candidates() {
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use std::sync::Mutex;
    use tracing::instrument::WithSubscriber as _;

    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let _other_dispatch = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    for fixed_release in [
        None,
        Some(ReleasedRuntime {
            revision: 0,
            agent: binding().spec.image.uri,
            machine: None,
            lane_revisions: None,
        }),
    ] {
        let db = client.database(&format!(
            "cma_cold_diagnostics_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let worker = Worker {
            store: MongoColdPoolRetirements::open(&db, "test"),
            canaries: Catalog::default(),
            mutation_scope: None,
            fixed_release,
        };
        let mut provider = Provider {
            discovery_only: true,
            ..Provider::new(db.clone())
        };
        for name in ["pool-first", "pool-second"] {
            let mut binding = binding();
            binding.name = name.into();
            binding.uid = format!("{name}-uid");
            provider.inventory.push(NativePoolStatus {
                binding,
                desired_replicas: 0,
                ready_replicas: 0,
                observed: true,
            });
        }
        let adapter = CodexAdapter::with_backend(
            crate::warm_pools::tests::PoolBackend(provider),
            CodexSandboxSpec::default(),
        );
        let output = Output::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .without_time()
            .with_writer(move || writer.clone())
            .finish();
        register_sweep_member(&db).await;
        worker
            .sweep(&adapter, SWEEP_MEMBER)
            .with_subscriber(subscriber)
            .await
            .unwrap();
        {
            let bytes = output.0.lock().unwrap();
            let log = serde_json::Deserializer::from_slice(&bytes)
                .into_iter::<serde_json::Value>()
                .map(Result::unwrap)
                .find(|line| line["fields"]["message"] == "classified native cold pool definitions")
                .unwrap();
            let fields = &log["fields"];
            assert_eq!(fields["counts"], r#"{"ReleaseUnsettled": 2}"#);
            assert_eq!(
                fields["release_unsettled_counts"],
                r#"{"agent": {"missing_record": 2}, "machine": {"missing_record": 2}}"#
            );
            assert_eq!(fields["discovery_only"], true);
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_fixed_pin_startup_advances_discovery_with_mutations_authorized() {
    use crate::store::{native_pool_admission::MongoNativePoolAdmission, RetiredCheckpointStorage};
    use layer2_core::sandbox::SandboxPolicy;
    use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
    use mongodb::bson::DateTime;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("cma_fixed_cold_{}", uuid::Uuid::new_v4().simple()));
    let pinned_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let overrides = [
        ("CHRONO_DEPLOYMENT_ID", "test"),
        ("CHRONO_SANDBOX_IMAGE", &pinned_image),
    ];
    let mut config = crate::config::configured_fixture(&overrides).unwrap();
    let stores = crate::store::MongoStores::open(
        client,
        db.name(),
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    assert!(stores.runtime_pointer.is_none());
    register_sweep_member(&db).await;
    let admission = Arc::new(
        MongoNativePoolAdmission::for_sandbox_store(
            &stores.sandbox_model,
            "fixture",
            "fixture",
            "test",
        )
        .unwrap(),
    );

    let binding = binding();
    let seeded = worker(&db).await;
    authorize(
        &db,
        &admission.cold_pool_scope(),
        doc! {"mode":"one_pair", "config_sha256":&binding.config_sha256,
        "pool_uid":&binding.uid, "template_uid":&binding.template_uid},
    )
    .await;
    let lease = seeded.store.claim_sweep().await.unwrap().unwrap();
    assert_eq!(
        seeded.store.durable_hold(&lease, &binding).await.unwrap(),
        None
    );
    seeded
        .store
        .claim_retirement(&lease, &binding)
        .await
        .unwrap()
        .unwrap();
    let rows = db.collection::<Document>("native_cold_pool_retirements");
    let leader = doc! {"_id":{"deployment":"test","leader":true}};
    let retirement = doc! {"_id.pool_uid": &binding.uid};
    let original = rows.find_one(retirement.clone()).await.unwrap().unwrap();
    rows.update_one(
        leader.clone(),
        doc! {"$set":{
            "lease_until":DateTime::from_millis(0), "due_at":DateTime::from_millis(0),
        }},
    )
    .await
    .unwrap();

    let mut provider = Provider {
        discovery_only: true,
        ..Provider::new(db.clone())
    };
    provider.inventory.push(NativePoolStatus {
        binding: binding.clone(),
        desired_replicas: 0,
        ready_replicas: 0,
        observed: true,
    });
    for index in 1..=DISCOVERY_BATCH {
        let mut other = binding.clone();
        other.name = format!("pool-fixture-{index}");
        other.uid = format!("pool-uid-{index}");
        provider.inventory.push(NativePoolStatus {
            binding: other,
            desired_replicas: u32::from(index == DISCOVERY_BATCH),
            ready_replicas: 0,
            observed: true,
        });
    }
    let marks = provider.marks.clone();
    let removals = provider.removals.clone();
    let template_removals = provider.template_removals.clone();
    let discoveries = provider.discoveries.clone();
    let adapter = Arc::new(CodexAdapter::with_backend(
        crate::warm_pools::tests::PoolBackend(provider),
        CodexSandboxSpec::default(),
    ));
    let (shutdown, signal) = watch::channel(false);
    let compose = |config: &crate::config::Config| {
        crate::composition::RuntimeServices::new(
            config,
            &stores,
            adapter.clone(),
            Arc::new(SandboxPolicy::default()),
            Some(admission.clone()),
        )
        .unwrap()
    };
    assert!(!config.features.fixed_pin_cold_pool_discovery);
    assert!(compose(&config)
        .warm_pools
        .spawn_cold_pool_discovery(SWEEP_MEMBER.into(), signal.clone())
        .is_none());

    let enabled = [
        overrides[0],
        overrides[1],
        ("CHRONO_FIXED_PIN_COLD_POOL_DISCOVERY_ENABLED", "true"),
    ];
    config = crate::config::configured_fixture(&enabled).unwrap();
    let runtime = compose(&config);
    assert!(runtime.pointer.is_none());
    let worker = runtime
        .warm_pools
        .spawn_cold_pool_discovery(SWEEP_MEMBER.into(), signal)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let row = rows.find_one(leader.clone()).await.unwrap().unwrap();
            if row.get_str("after_pool").is_ok() {
                assert_eq!(row.get_str("after_pool").unwrap(), "pool-fixture-7");
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the fixed-pin worker should advance the shared cursor");
    shutdown.send(true).unwrap();
    worker.await.unwrap();
    let discovered = discoveries.lock().unwrap().clone();
    assert_eq!(discovered.len(), DISCOVERY_BATCH);
    assert!(discovered.contains(&binding));
    assert_eq!(marks.load(Ordering::Relaxed), 0);
    assert_eq!(removals.load(Ordering::Relaxed), 0);
    assert_eq!(template_removals.load(Ordering::Relaxed), 0);
    assert_eq!(rows.find_one(retirement).await.unwrap().unwrap(), original);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_worker_rechecks_durable_targets_after_marking() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    for (after_mark, expected_removals) in [(AfterMark::Target, 0), (AfterMark::None, 1)] {
        let db = client.database(&format!(
            "cma_cold_worker_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let worker = worker(&db).await;
        authorize(
            &db,
            worker.mutation_scope.as_ref().unwrap(),
            doc! {"mode":"all_eligible"},
        )
        .await;
        let provider = Provider {
            after_mark,
            ..Provider::new(db.clone())
        };
        let lease = worker.store.claim_sweep().await.unwrap().unwrap();
        let binding = binding();
        worker.retire(&provider, &lease, &binding).await.unwrap();
        assert_eq!(provider.marks.load(Ordering::Relaxed), 1);
        assert_eq!(provider.removals.load(Ordering::Relaxed), expected_removals);
        worker.retire(&provider, &lease, &binding).await.unwrap();
        assert_eq!(provider.marks.load(Ordering::Relaxed), 1);
        assert_eq!(provider.removals.load(Ordering::Relaxed), expected_removals);
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_worker_holds_released_claim_disagreement_before_and_after_marking() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let (consistent, binding) = released_native_home();
    let mut conflicting = consistent.clone();
    change_released_home_receipt_claim(&mut conflicting, "uid", "other-claim");

    for (sandbox, after_mark, expected_marks, expected_removals) in [
        (conflicting.clone(), AfterMark::None, 0, 0),
        (
            consistent.clone(),
            AfterMark::ReleasedHome(conflicting),
            1,
            0,
        ),
        (consistent, AfterMark::None, 1, 1),
    ] {
        let db = client.database(&format!(
            "cma_cold_receipt_{}",
            uuid::Uuid::new_v4().simple()
        ));
        db.collection::<Document>("sandboxes")
            .insert_one(sandbox)
            .await
            .unwrap();
        let worker = worker(&db).await;
        authorize(
            &db,
            worker.mutation_scope.as_ref().unwrap(),
            doc! {"mode":"all_eligible"},
        )
        .await;
        let provider = Provider {
            after_mark,
            ..Provider::new(db.clone())
        };
        let lease = worker.store.claim_sweep().await.unwrap().unwrap();
        worker.retire(&provider, &lease, &binding).await.unwrap();
        assert_eq!(provider.marks.load(Ordering::Relaxed), expected_marks);
        assert_eq!(provider.removals.load(Ordering::Relaxed), expected_removals);
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_worker_defaults_off_and_rechecks_switch_between_deletes() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_cold_switch_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let worker = worker(&db).await;
    let scope = worker.mutation_scope.as_ref().unwrap();
    let provider = Provider {
        revoke_after_pool: Some(scope.clone()),
        ..Provider::new(db.clone())
    };
    let lease = worker.store.claim_sweep().await.unwrap().unwrap();
    let binding = binding();
    assert_eq!(
        worker.mutation_mode().await.unwrap(),
        (MutationMode::Discovery {})
    );
    worker.retire(&provider, &lease, &binding).await.unwrap();
    assert_eq!(provider.marks.load(Ordering::Relaxed), 0);

    authorize(&db, scope, doc! {"mode":"all_eligible","extra":true}).await;
    assert_eq!(
        worker.mutation_mode().await.unwrap(),
        (MutationMode::Discovery {})
    );
    authorize(
        &db,
        scope,
        doc! {
            "mode":"one_pair", "config_sha256":&binding.config_sha256,
            "pool_uid":&binding.uid, "template_uid":"replacement",
        },
    )
    .await;
    worker.retire(&provider, &lease, &binding).await.unwrap();
    assert_eq!(provider.marks.load(Ordering::Relaxed), 0);

    authorize(
        &db,
        scope,
        doc! {
            "mode":"one_pair", "config_sha256":&binding.config_sha256,
            "pool_uid":&binding.uid, "template_uid":&binding.template_uid,
        },
    )
    .await;
    worker.retire(&provider, &lease, &binding).await.unwrap();
    assert_eq!(provider.marks.load(Ordering::Relaxed), 1);
    assert_eq!(provider.removals.load(Ordering::Relaxed), 1);
    assert_eq!(provider.template_removals.load(Ordering::Relaxed), 0);
    let mode = worker.mutation_mode().await.unwrap();
    assert_eq!(mode, MutationMode::Discovery {});
    assert!(worker.store.due(&lease, 1, &mode).await.unwrap().is_empty());
    let pending = db
        .collection::<Document>("native_cold_pool_retirements")
        .find_one(doc! {"_id.pool_uid":&binding.uid})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.get_str("phase").unwrap(), "removing");
    db.drop().await.unwrap();
}
