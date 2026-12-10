use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime};

use layer2_core::{
    agent_ownership::{Member, OwnershipCoordinator, OwnershipStore, PROTOCOL_VERSION},
    sandbox::{store::SandboxReconciliationStore, SandboxPolicy, SandboxStoreError},
};
use layer3_adapter::{
    codex::{CodexAdapter, CodexSandboxSpec},
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope,
    HomeVolumeStore, InventoryCursor,
};
use mongodb::bson::{doc, DateTime, Document};
use tokio::{sync::Notify, time::Instant};

use crate::{
    agent_manager::shard_router::{DispatchRouting, ShardRouter},
    sandbox::SandboxReconciler,
    store::{agent_ownership::MongoAgentOwnership, MongoSandboxStore},
};

use super::mongo_fixture::Fixture;

const DEPLOYMENT: &str = "e2-rank-zero-fixture";

pub(super) async fn assert_rank_zero_inventory() {
    let fixture = Fixture::new().await;
    let store = Arc::new(fixture.store.clone());
    let membership = Arc::new(
        MongoAgentOwnership::open(fixture.db.client(), fixture.db.name())
            .await
            .unwrap(),
    );
    let first = OwnershipCoordinator::register(membership.clone(), member("fixture-a"))
        .await
        .unwrap();
    let second = OwnershipCoordinator::register(membership.clone(), member("fixture-b"))
        .await
        .unwrap();
    first.refresh_membership_view().await.unwrap();
    let (former_router, former_routing) = route(first);
    let (successor_router, successor_routing) = route(second.clone());
    let former_view = former_routing.snapshot(Instant::now()).unwrap();
    let former_scope = former_view.work_scope().unwrap();
    assert!(former_view.is_rank_zero());
    assert!(!successor_routing
        .snapshot(Instant::now())
        .unwrap()
        .is_rank_zero());

    let homes = Arc::new(Homes::new());
    let former = reconciler(&store, &homes, former_routing.clone());
    let successor = reconciler(&store, &homes, successor_routing.clone());
    assert!(finish(&successor).await.is_ok());
    assert_eq!(homes.listed.load(Ordering::Acquire), 0);
    assert!(homes.removed.lock().unwrap().is_empty());

    let selector = doc! {"_id.deployment": DEPLOYMENT, "_id.orphan_reconciliation": true};
    let rows = fixture
        .db
        .collection::<Document>("native_cold_pool_retirements");
    assert!(rows.find_one(selector.clone()).await.unwrap().is_none());
    let mut enumeration = tokio::spawn(async move { finish(&former).await });
    tokio::select! {
        _ = homes.entered.notified() => {}
        completed = &mut enumeration => panic!("leader never reached provider enumeration: {completed:?}"),
        _ = tokio::time::sleep(Duration::from_secs(3)) => panic!("leader did not start provider enumeration"),
    }
    let row = rows.find_one(selector.clone()).await.unwrap().unwrap();
    let fence = row.get_i64("fence").unwrap();
    assert_eq!(row.get_str("member").unwrap(), "fixture-a");
    assert!(store
        .confirm_global_reconciliation(DEPLOYMENT, &former_scope, u64::try_from(fence).unwrap())
        .await
        .unwrap());

    membership.heartbeat("fixture-a", true).await.unwrap();
    second.refresh_membership_view().await.unwrap();
    apply_sample(&successor_router, &second);
    let successor_view = successor_routing.snapshot(Instant::now()).unwrap();
    let successor_scope = successor_view.work_scope().unwrap();
    assert!(successor_view.is_rank_zero());

    // Model lease expiry while the provider read is held. The new owner still
    // has to acquire a fresh fence through the production claim path.
    let mut expiry_match = selector.clone();
    expiry_match.extend(doc! {"member": "fixture-a", "fence": fence});
    assert_eq!(
        rows.update_one(
            expiry_match,
            doc! {"$set": {"lease_until": DateTime::from_millis(0)}},
        )
        .await
        .unwrap()
        .modified_count,
        1,
    );
    let next_fence = store
        .claim_global_reconciliation(DEPLOYMENT, &successor_scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_fence, u64::try_from(fence).unwrap() + 1);
    assert!(former_routing
        .snapshot(Instant::now())
        .unwrap()
        .is_rank_zero());
    homes.resume.notify_one();
    assert!(matches!(
        enumeration.await.unwrap(),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(homes.listed.load(Ordering::Acquire), 1);
    assert!(homes.removed.lock().unwrap().is_empty());

    former_router.drain();
    finish(&successor).await.unwrap();
    assert_eq!(homes.listed.load(Ordering::Acquire), 2);
    assert_eq!(
        homes.removed.lock().unwrap().as_slice(),
        std::slice::from_ref(&homes.orphan.request.volume_id)
    );
    let committed = rows.find_one(selector).await.unwrap().unwrap();
    assert_eq!(committed.get_str("member").unwrap(), "fixture-b");
    assert_eq!(
        committed.get_i64("fence").unwrap(),
        i64::try_from(next_fence).unwrap()
    );
    fixture.db.drop().await.unwrap();
}

fn member(instance_id: &str) -> Member {
    Member {
        instance_id: instance_id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "https://example.invalid".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 8,
    }
}

fn route(coordinator: Arc<OwnershipCoordinator>) -> (Arc<ShardRouter>, DispatchRouting) {
    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    apply_sample(&router, &coordinator);
    let routing = DispatchRouting::new(coordinator, router.clone());
    (router, routing)
}

fn apply_sample(router: &ShardRouter, coordinator: &OwnershipCoordinator) {
    let sample = coordinator.subscribe_membership().borrow().clone();
    router.replace_membership(&sample, Instant::now()).unwrap();
}

fn reconciler(
    store: &Arc<MongoSandboxStore>,
    homes: &Arc<Homes>,
    routing: DispatchRouting,
) -> SandboxReconciler {
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    SandboxReconciler::new(
        store.clone(),
        Arc::new(adapter.with_home_volumes(homes.clone())),
        Arc::new(SandboxPolicy::default()),
        DEPLOYMENT.into(),
    )
    .with_dispatch_routing(routing, store.clone(), true)
}

async fn finish(reconciler: &SandboxReconciler) -> Result<(), SandboxStoreError> {
    for _ in 0..24 {
        if reconciler.run_due(SystemTime::now()).await? {
            return Ok(());
        }
    }
    panic!("reconciliation did not finish its bounded inventory");
}

#[derive(Clone)]
struct Homes {
    orphan: HomeVolumeAttachment,
    hold_first: Arc<AtomicBool>,
    entered: Arc<Notify>,
    resume: Arc<Notify>,
    listed: Arc<AtomicUsize>,
    removed: Arc<Mutex<Vec<String>>>,
}

impl Homes {
    fn new() -> Self {
        let request = HomeVolumeRequest {
            scope: Some(HomeVolumeScope::from_authority("fixture-home-v1", &["local"]).unwrap()),
            volume_id: "e2-orphan-volume".into(),
            sandbox_id: "sbx-e2-orphan".into(),
            policy: HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-disk".into(),
                capacity_gib: 1,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-seed-generation".into(),
            },
        };
        let receipt = HomeVolumeReceipt {
            native_authority: None,
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "fixture-orphan-storage".into(),
            storage_generation: "fixture-orphan-generation".into(),
        };
        Self {
            orphan: HomeVolumeAttachment { request, receipt },
            hold_first: Arc::new(AtomicBool::new(true)),
            entered: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
            listed: Arc::new(AtomicUsize::new(0)),
            removed: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait::async_trait]
impl InventoryCursor<HomeVolumeAttachment> for Homes {
    async fn advance(&mut self) -> layer3_adapter::Result<Option<Vec<HomeVolumeAttachment>>> {
        self.listed.fetch_add(1, Ordering::AcqRel);
        if self.hold_first.swap(false, Ordering::AcqRel) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        Ok(Some(vec![self.orphan.clone()]))
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for Homes {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        self.orphan.request.scope.clone()
    }

    fn inventory_cursor(&self) -> Option<Box<dyn InventoryCursor<HomeVolumeAttachment>>> {
        Some(Box::new(self.clone()))
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        panic!("orphan discovery uses the resumable inventory")
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("orphan reconciliation cannot provision a home")
    }

    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        home.validate_for(&home.request.sandbox_id)
    }

    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(request, &self.orphan.request);
        assert_eq!(receipt, Some(&self.orphan.receipt));
        self.removed.lock().unwrap().push(request.volume_id.clone());
        Ok(())
    }
}
