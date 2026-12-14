use std::{sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Extension, Router,
};
use layer1_public::{
    rest::{admin, creation_outcomes::Operation},
    AuthenticatedCaller, AuthenticatedSubject,
};
use layer2_core::{
    profiles::store::InMemoryProfileStore,
    sandbox::{store::InMemorySandboxStore, SandboxOperatorService, StoredSandboxRetirement},
    warm_pool::{LaneRelease, WarmPoolLane},
    ActivityService, PlatformSettingsService,
};
use layer3_adapter::{PinnedReleasedRuntime, SandboxCapacity};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tower::ServiceExt;

use super::super::{
    fakes::{image, spec, FakeControl, FakePlanner, FakeWake, MEMBER},
    operator,
};
use crate::{
    store::{
        warm_pools_v2::{migrate_test_db, MongoWarmPoolV2Store},
        MongoActivityStore, MongoAgentLifecycleStore, MongoPlatformSettingsStore,
    },
    warm_pools_v2::{
        admin_service::WarmPoolV2Administration,
        ports::{now_ms, PoolStore},
        reconciler::PoolTargetReconciler,
        release_controller::LaneReleaseController,
        release_source::{LaneDefaults, ReleasedRuntimeDesiredSource},
        store_bridge::WarmPoolV2StoreBridge,
    },
};

pub(super) const LANE: WarmPoolLane = WarmPoolLane::Agent;
pub(super) const POOLS: &str = "/api/v1/admin/warm-pools";

pub(super) struct Fixture {
    pub db: Database,
    pub mongo: Arc<MongoWarmPoolV2Store>,
    pub store: Arc<WarmPoolV2StoreBridge>,
    pub control: Arc<FakeControl>,
    pub admin: Router,
}

impl Fixture {
    pub async fn start() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        Self::with_client(client).await
    }

    pub async fn with_client(client: mongodb::Client) -> Self {
        let db = client.database(&format!(
            "selectable_pool_{}",
            uuid::Uuid::new_v4().simple()
        ));
        migrate_test_db(&db).await;
        let mongo = Arc::new(MongoWarmPoolV2Store::new(&db, "fixture"));
        let store = Arc::new(WarmPoolV2StoreBridge::new(
            mongo.clone(),
            mongo.clone(),
            Arc::new(FakePlanner),
        ));
        store.seed_lane_releases(now_ms()).await.unwrap();
        let control = Arc::new(FakeControl::default());
        let admin = admin_router(
            &db,
            Arc::new(WarmPoolV2Administration::new(
                store.clone(),
                control.clone(),
                source(1, &db),
                Arc::new(FakePlanner),
                Arc::new(FakeWake::default()),
                MEMBER.into(),
                true,
            )),
        )
        .await;
        Self {
            db,
            mongo,
            store,
            control,
            admin,
        }
    }

    pub async fn lane(&self) -> LaneRelease {
        self.store
            .lane_releases(&[LANE.shard_id()])
            .await
            .unwrap()
            .pop()
            .unwrap()
    }

    pub async fn stage(&self, version: u32) -> String {
        self.release_step(version).await;
        self.lane().await.candidate.unwrap().pool_id
    }

    pub async fn release_step(&self, version: u32) {
        let controller = LaneReleaseController::new(
            self.store.clone(),
            self.control.clone(),
            source(version, &self.db),
            Arc::new(FakeWake::default()),
        );
        controller
            .evaluate(&self.lane().await, MEMBER, now_ms())
            .await
            .unwrap();
    }

    pub async fn seed_serving(&self) -> String {
        let id = self.stage(1).await;
        self.reconcile(&id).await;
        self.control.set_ready(&id, 2);
        self.release_step(1).await;
        assert_eq!(
            self.lane().await.active_default_pool_id.as_deref(),
            Some(id.as_str())
        );
        id
    }

    pub async fn reconcile(&self, id: &str) {
        let row = self.store.pool_target(id).await.unwrap().unwrap();
        PoolTargetReconciler::new(
            self.store.clone(),
            self.control.clone(),
            Arc::new(FakeWake::default()),
        )
        .reconcile(&row, &[self.lane().await], MEMBER, now_ms())
        .await
        .unwrap();
    }

    pub async fn disable(&self, id: &str) {
        let revision = self.store.pool_target(id).await.unwrap().unwrap().revision;
        let (status, body) = send(
            &self.admin,
            Method::PUT,
            &format!("{POOLS}/{id}"),
            &format!("disable-{id}-{revision}"),
            json!({"expected_revision":revision,"target_replicas":0}),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    }

    pub async fn create(&self, cpu: u32, key: &str) -> (StatusCode, Value) {
        send(
            &self.admin,
            Method::POST,
            POOLS,
            key,
            json!({"cpu_millis":cpu,"memory_mib":4096,"target_replicas":2}),
        )
        .await
    }

    pub async fn rows(&self, name: &str) -> Vec<Document> {
        use futures_util::TryStreamExt;
        self.db
            .collection::<Document>(name)
            .find(doc! {})
            .sort(doc! {"_id":1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    pub async fn agent(&self, key: &str) -> (SandboxCapacity, Option<String>) {
        let store = Arc::new(MongoAgentLifecycleStore::open(&self.db).await.unwrap());
        let (app, _held_worker_slots) =
            crate::agent_lifecycle::creation_test_router(&self.db, store.clone()).await;
        let (status, receipt) = send(
            &app,
            Method::POST,
            Operation::AgentBootstrap.path(),
            key,
            json!({"name":"Pool fixture"}),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
        let op = store
            .claim(receipt["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        (op.input.capacity.unwrap(), op.input.resolved_image)
    }
}

fn source(version: u32, db: &Database) -> Arc<ReleasedRuntimeDesiredSource> {
    Arc::new(ReleasedRuntimeDesiredSource::new(
        Arc::new(PinnedReleasedRuntime::new(
            image(LANE, version),
            Some(image(WarmPoolLane::Machine, version)),
        )),
        Arc::new(FakePlanner),
        LaneDefaults {
            capacity: SandboxCapacity::default(),
            home: spec(&image(LANE, version), 1000, 1024).home,
            replicas: 2,
        },
        Some(LaneDefaults {
            capacity: SandboxCapacity::default(),
            home: spec(&image(WarmPoolLane::Machine, version), 1000, 1024).home,
            replicas: 2,
        }),
        Arc::new(Notify::new()),
        Some(db.clone()),
    ))
}

async fn admin_router(db: &Database, pools: Arc<WarmPoolV2Administration>) -> Router {
    let activity = ActivityService::new(Arc::new(
        MongoActivityStore::open(db.client(), db.name(), Duration::from_secs(86400))
            .await
            .unwrap(),
    ));
    let settings = Arc::new(PlatformSettingsService::new(
        Arc::new(
            MongoPlatformSettingsStore::open(db.client(), db.name())
                .await
                .unwrap(),
        ),
        activity.clone(),
    ));
    let sandboxes = Arc::new(InMemorySandboxStore::default());
    let operators = Arc::new(SandboxOperatorService::new(
        sandboxes.clone(),
        Arc::new(InMemoryProfileStore::default()),
        Arc::new(StoredSandboxRetirement::new(sandboxes)),
        activity.clone(),
    ));
    let caller = operator();
    admin::router(admin::AdminState::new(settings, operators, activity).with_warm_pools(pools))
        .layer(Extension(AuthenticatedSubject(caller.subject.clone())))
        .layer(Extension(caller.authorization.clone()))
        .layer(Extension(AuthenticatedCaller(caller)))
}

pub(super) async fn send(
    app: &Router,
    method: Method,
    path: &str,
    key: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header("Idempotency-Key", key)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes))),
    )
}
