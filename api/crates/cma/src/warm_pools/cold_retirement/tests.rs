use super::*;
use crate::store::{
    native_cold_pool_retirements::tests::{
        binding, change_released_home_receipt_claim, released_native_home,
    },
    released_runtimes::MongoReleasedRuntimes,
};
use layer2_core::released_runtime::{ReleasedLane, ReleasedLaneRecord};
use layer3_adapter::agent_sandbox::{
    ColdPoolHold, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolSpec, NativePoolStatus,
};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Provider {
    database: Database,
    after_mark: AfterMark,
    marks: AtomicUsize,
    removals: AtomicUsize,
    revoke_after_pool: Option<HomeVolumeScope>,
    template_removals: AtomicUsize,
}

enum AfterMark {
    None,
    Target,
    ReleasedHome(Document),
}

#[async_trait::async_trait]
impl NativePoolControl for Provider {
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
        unreachable!()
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
    }
}

async fn authorize(database: &Database, scope: &HomeVolumeScope, authorization: Document) {
    let rows = cma_am_mongo_primitives::majority_collection::<Document>(
        database,
        "native_cold_pool_retirements",
    );
    rows.update_one(
        doc! {"_id":{"mutation_scope": mongodb::bson::serialize_to_bson(scope).unwrap()}},
        doc! {"$set":{"document_schema_version":1_i64,"authorization":authorization}},
    )
    .upsert(true)
    .await
    .unwrap();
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
            database: db.clone(),
            after_mark,
            marks: AtomicUsize::new(0),
            removals: AtomicUsize::new(0),
            revoke_after_pool: None,
            template_removals: AtomicUsize::new(0),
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
            database: db.clone(),
            after_mark,
            marks: AtomicUsize::new(0),
            removals: AtomicUsize::new(0),
            revoke_after_pool: None,
            template_removals: AtomicUsize::new(0),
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
        database: db.clone(),
        after_mark: AfterMark::None,
        marks: AtomicUsize::new(0),
        removals: AtomicUsize::new(0),
        revoke_after_pool: Some(scope.clone()),
        template_removals: AtomicUsize::new(0),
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
