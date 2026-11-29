use super::*;
use crate::store::{
    native_cold_pool_retirements::tests::binding, released_runtimes::MongoReleasedRuntimes,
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
    add_target: bool,
    marks: AtomicUsize,
    removals: AtomicUsize,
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
    ) -> layer3_adapter::Result<bool> {
        self.marks.fetch_add(1, Ordering::Relaxed);
        if self.add_target {
            self.database.collection::<Document>("native_warm_pool_targets")
                .insert_one(doc! {
                    "_id":"late-zero", "plan":{"deployment":"test","config_sha256":&binding.config_sha256},
                    "target_replicas":0, "binding":{"uid":&binding.uid}
                }).await.unwrap();
        }
        Ok(true)
    }

    async fn retire_cold_pool_outcome(
        &self,
        _: &NativePoolBinding,
    ) -> layer3_adapter::Result<NativePoolRetirement> {
        self.removals.fetch_add(1, Ordering::Relaxed);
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

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_retirement_worker_rechecks_durable_targets_after_marking() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    for (add_target, expected_removals) in [(true, 0), (false, 1)] {
        let db = client.database(&format!(
            "cma_cold_worker_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let lanes = MongoReleasedRuntimes::open(&db, "test");
        let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        for lane in [ReleasedLane::Agent, ReleasedLane::Machine] {
            let release =
                ReleasedLaneRecord::bootstrap(lane, image.clone(), "2025-01-01T00:00:00Z").unwrap();
            lanes.bootstrap(release).await.unwrap();
        }
        let worker = Worker {
            store: MongoColdPoolRetirements::open(&db, "test"),
            canaries: Catalog::default(),
            provider_mutations: true,
        };
        let provider = Provider {
            database: db.clone(),
            add_target,
            marks: AtomicUsize::new(0),
            removals: AtomicUsize::new(0),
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
