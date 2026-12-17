use super::*;
use axum::{
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use cma_runtime_policy::{
    Freshness, RegistryV1, Revision, RuntimeSwitchKey, SnapshotVersion, ValidatedSnapshot,
};

#[tokio::test]
async fn stale_successful_projection_cannot_renew_outbound_authority() {
    let manager = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let gateway = Arc::new(SnapshotCell::platform(Scope::EventGateway));
    let epoch = uuid::Uuid::new_v4();
    let install = |revision, source_age| {
        let version = SnapshotVersion::v1(epoch, Revision::new(revision).unwrap());
        let mut values = RegistryV1::defaults(Scope::AgentManager);
        values.insert(RuntimeSwitchKey::GatewayContextDiagnostics, true);
        let snapshot =
            ValidatedSnapshot::from_effective(version, Scope::AgentManager, values).unwrap();
        manager
            .install(snapshot, Instant::now(), source_age)
            .unwrap();
    };
    install(1, Duration::from_secs(31));
    let app = Router::new()
        .route("/oauth/token", post(|| async {
            Json(serde_json::json!({
                "access_token": "synthetic-policy-token", "token_type": "Bearer", "expires_in": 60,
            }))
        }))
        .route(PATH, get({
            let manager = manager.clone();
            move |headers: HeaderMap| {
                assert_eq!(headers["authorization"], "Bearer synthetic-policy-token");
                let value = manager.event_gateway_projection(Instant::now()).unwrap();
                async move { Json(value) }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let refresh = Refresh {
        client: reqwest::Client::new(),
        endpoint: format!("{origin}{PATH}").parse().unwrap(),
        auth: ServiceAuth::account(
            &origin,
            crate::config::ServiceAccountConfig {
                client_id: "fixture".into(),
                client_secret: cmaeg_core::channel::Secret::new("synthetic-account-material"),
            },
        )
        .unwrap(),
        policy: gateway.clone(),
    };
    assert!(!gateway.for_operation(Instant::now()).allows_new_outbound());
    for _ in 0..2 {
        assert_eq!(refresh.refresh_once().await, "accepted");
        let policy = gateway.for_operation(Instant::now());
        assert!(policy.source_age().unwrap() >= Duration::from_secs(31));
        assert_eq!(policy.freshness(), Freshness::Stale);
        assert_eq!(
            policy.enabled(RuntimeSwitchKey::GatewayContextDiagnostics),
            Some(true)
        );
        assert!(!policy.allows_new_outbound());
    }
    install(2, Duration::ZERO);
    assert_eq!(refresh.refresh_once().await, "accepted");
    let policy = gateway.for_operation(Instant::now());
    assert_eq!(policy.version().unwrap().revision.get(), 2);
    assert!(policy.allows_new_outbound());
    server.abort();
    let _ = server.await;
}

struct RefreshFailures {
    attempts: std::sync::Mutex<Vec<Instant>>,
    limit: usize,
}

impl metrics::Recorder for RefreshFailures {
    fn describe_counter(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_gauge(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_histogram(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn register_counter(&self, key: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Counter {
        if key.name() == "cmaeg_runtime_switch_refresh_total" {
            let attempts = {
                let mut attempts = self.attempts.lock().unwrap();
                attempts.push(Instant::now());
                attempts.len()
            };
            if attempts <= self.limit {
                panic!("synthetic refresh failure after projection installation");
            }
        }
        metrics::Counter::noop()
    }
    fn register_gauge(&self, _: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Gauge {
        metrics::Gauge::noop()
    }
    fn register_histogram(
        &self,
        _: &metrics::Key,
        _: &metrics::Metadata<'_>,
    ) -> metrics::Histogram {
        metrics::Histogram::noop()
    }
}

fn install(cell: &SnapshotCell, epoch: uuid::Uuid, revision: i64, age: Duration) {
    let scope = Scope::AgentManager;
    let version = SnapshotVersion::v1(epoch, Revision::new(revision).unwrap());
    let snapshot =
        ValidatedSnapshot::from_effective(version, scope, RegistryV1::defaults(scope)).unwrap();
    cell.install(snapshot, Instant::now(), age).unwrap();
}

async fn start_origin(manager: Arc<SnapshotCell>) -> (Refresh, tokio::task::JoinHandle<()>) {
    let app = Router::new().route(
        PATH,
        get(move || {
            let projection = manager.event_gateway_projection(Instant::now()).unwrap();
            async move { Json(projection) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}{PATH}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let refresh = Refresh {
        client: reqwest::Client::new(),
        endpoint: endpoint.parse().unwrap(),
        auth: ServiceAuth::static_token(cmaeg_core::channel::Secret::new("fixture-token")),
        policy: Arc::new(SnapshotCell::platform(Scope::EventGateway)),
    };
    (refresh, server)
}

async fn wait_for(condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("supervised refresh must resume before the test deadline");
}

#[tokio::test]
async fn refresh_recovers_after_panic_without_renewing_stale_authority() {
    let recorder = RefreshFailures {
        attempts: Default::default(),
        limit: 1,
    };
    let _recording = metrics::set_default_local_recorder(&recorder);
    let manager = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let epoch = uuid::Uuid::new_v4();
    install(&manager, epoch, 1, Duration::ZERO);
    let (refresh, server) = start_origin(manager.clone()).await;
    let (cell, worker) = refresh.start();
    wait_for(|| cell.for_operation(Instant::now()).freshness() == Freshness::Stale).await;

    let original = cell.for_operation(Instant::now());
    assert_eq!(original.version().unwrap().epoch, epoch);
    assert_eq!(original.version().unwrap().revision.get(), 1);
    install(&manager, epoch, 2, Duration::from_secs(31));
    let revision = || {
        cell.for_operation(Instant::now())
            .version()
            .unwrap()
            .revision
            .get()
    };
    wait_for(|| revision() == 2).await;
    let stale = cell.for_operation(Instant::now());
    assert_eq!(stale.freshness(), Freshness::Stale);
    assert!(stale.source_age().unwrap() >= Duration::from_secs(31));
    assert!(!stale.allows_new_outbound());

    install(&manager, epoch, 3, Duration::ZERO);
    wait_for(|| revision() == 3).await;
    assert!(cell.for_operation(Instant::now()).allows_new_outbound());
    worker.stop().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn repeated_refresh_panics_back_off_and_stop_without_discarding_the_snapshot() {
    let recorder = RefreshFailures {
        attempts: Default::default(),
        limit: usize::MAX,
    };
    let _recording = metrics::set_default_local_recorder(&recorder);
    let manager = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let epoch = uuid::Uuid::new_v4();
    install(&manager, epoch, 1, Duration::from_secs(31));
    let (refresh, server) = start_origin(manager).await;
    let (cell, worker) = refresh.start();
    wait_for(|| recorder.attempts.lock().unwrap().len() == 3).await;
    {
        let attempts = recorder.attempts.lock().unwrap();
        assert!(attempts[1] - attempts[0] >= INTERVAL);
        assert!(attempts[2] - attempts[1] >= 2 * INTERVAL);
    }
    let held = cell.for_operation(Instant::now());
    assert_eq!(held.version().unwrap().epoch, epoch);
    assert_eq!(held.version().unwrap().revision.get(), 1);
    assert!(held.source_age().unwrap() >= Duration::from_secs(31));
    assert_eq!(held.freshness(), Freshness::Stale);
    assert!(!held.allows_new_outbound());

    tokio::time::timeout(Duration::from_secs(1), worker.stop())
        .await
        .expect("stopping the worker must cancel its pending restart");
    tokio::time::pause();
    tokio::time::advance(MAX_RESTART_DELAY * 2).await;
    assert_eq!(recorder.attempts.lock().unwrap().len(), 3);
    server.abort();
    let _ = server.await;
}
