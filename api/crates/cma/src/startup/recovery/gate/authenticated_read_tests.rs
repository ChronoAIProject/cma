use super::*;
use crate::activity::{ingress, ActivityRecorder};
use axum::{
    body::to_bytes,
    middleware::from_fn_with_state,
    routing::{get, post},
};
use cma_auth::{auth, dependency_test_support::Peer};
use layer1_public::AuthenticatedSubject;
use layer2_core::{ActivityService, DetailKey, SubjectId};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct ProtectedRequest {
    gate: Gate,
    store: Arc<ingress::tests::Store>,
    reads: Arc<AtomicUsize>,
    reader: Arc<Semaphore>,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    reply: tokio::task::JoinHandle<Response>,
    issued: Instant,
}

impl ProtectedRequest {
    async fn start(issuer: &mut Peer, slow: bool) -> Self {
        Self::issue(issuer, slow, Method::GET, "/api/v1/agents/agt_fixture").await
    }

    async fn issue(issuer: &mut Peer, slow: bool, method: Method, path: &str) -> Self {
        let flight = Self::begin(issuer, slow, method, path);
        let discovery = issuer.next().await;
        assert_eq!(discovery.uri.path(), "/.well-known/openid-configuration");
        discovery.json(json!({
            "authorization_endpoint": format!("{}/authorize", issuer.origin),
            "token_endpoint": format!("{}/token", issuer.origin),
            "userinfo_endpoint": format!("{}/userinfo", issuer.origin),
            "introspection_endpoint": format!("{}/introspect", issuer.origin),
        }));
        flight
    }

    fn begin(issuer: &Peer, slow: bool, method: Method, path: &str) -> Self {
        let auth = auth::test_support::contract_auth(
            crate::auth::http_projection::PROJECTION,
            &issuer.origin,
        )
        .with_creation_outcomes_enabled(true);
        let gate = Gate::new();
        let router = gate.router_for(auth.fixture_mode());
        let store = Arc::new(ingress::tests::Store::default());
        let recorder = ActivityRecorder::new(ActivityService::new(store.clone()));
        let admission = ingress::Admission::new(&recorder, None);
        let reads = Arc::new(AtomicUsize::new(0));
        let reader = Arc::new(Semaphore::new(1));
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let handler = {
            let release = release.clone();
            let entered = entered.clone();
            let reads = reads.clone();
            let reader = reader.clone();
            move |subject: AuthenticatedSubject| async move {
                reads.fetch_add(1, Ordering::SeqCst);
                let _permit = reader.acquire().await.unwrap();
                entered.notify_one();
                if slow {
                    release.notified().await;
                }
                subject.0.as_str().to_owned()
            }
        };
        let app = Router::new()
            .route("/api/v1/agents/{id}", get(handler.clone()))
            .route("/api/v1/agents", post(handler.clone()))
            .route(
                layer1_public::rest::creation_outcomes::LOOKUP_PATH,
                post(handler),
            )
            .layer(from_fn_with_state(recorder, crate::activity::record))
            .layer(from_fn_with_state(auth, auth::attach_subject))
            .layer(from_fn_with_state(admission, ingress::audit));
        let dependency = super::super::Dependency::default();
        dependency.checked(Instant::now(), true);
        assert!(gate.publish(Generation::new(app, None, None, Some(dependency))));
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer synthetic-reader")
            .body(Body::empty())
            .unwrap();
        let issued = Instant::now();
        let reply = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
        Self {
            gate,
            store,
            reads,
            reader,
            entered,
            release,
            reply,
            issued,
        }
    }

    async fn finish(self, status: StatusCode, reads: usize) -> Response {
        let response = self.reply.await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(self.reads.load(Ordering::SeqCst), reads);
        assert_eq!(self.reader.available_permits(), 1);
        assert_eq!(self.gate.bounded.available_permits(), BOUNDED_REQUESTS);
        let rows = self.store.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].actor, (reads > 0).then(|| SubjectId::new("reader")));
        assert_eq!(
            rows[0].detail.get(DetailKey::HttpStatus),
            Some(status.as_str())
        );
        response
    }
}

async fn introspect(issuer: &mut Peer) -> cma_auth::dependency_test_support::Exchange {
    let exchange = issuer.next().await;
    assert_eq!(exchange.method, Method::POST);
    assert_eq!(exchange.uri.path(), "/introspect");
    exchange
}

fn valid() -> serde_json::Value {
    json!({"active": true, "sub": "reader", "permissions": ["cma:sandbox:use"]})
}

#[tokio::test]
async fn verified_creates_credit_only_time_queued_before_the_issuer() {
    let mut issuer = Peer::start().await;
    let auth =
        auth::test_support::contract_auth(crate::auth::http_projection::PROJECTION, &issuer.origin);
    let gate = Gate::new();
    let router = gate.router_for(auth.fixture_mode());
    let recorder = ActivityRecorder::new(ActivityService::new(Arc::new(
        ingress::tests::Store::default(),
    )));
    let creates = Arc::new(AtomicUsize::new(0));
    let observed = creates.clone();
    let app = Router::new()
        .route(
            "/api/v1/agents",
            post(move |_: AuthenticatedSubject| async move {
                observed.fetch_add(1, Ordering::SeqCst);
                StatusCode::CREATED
            }),
        )
        .layer(from_fn_with_state(recorder, crate::activity::record))
        .layer(from_fn_with_state(auth, auth::attach_subject));
    let dependency = super::super::Dependency::default();
    dependency.checked(Instant::now(), true);
    assert!(gate.publish(Generation::new(app, None, None, Some(dependency))));
    const COUNT: usize = 16;
    let started = Instant::now();
    let mut requests = Vec::new();
    for index in 0..COUNT {
        let request = Request::post("/api/v1/agents")
            .header("authorization", format!("Bearer synthetic-create-{index}"))
            .body(Body::empty())
            .unwrap();
        requests.push(tokio::spawn(router.clone().oneshot(request)));
    }
    let discovery = issuer.next().await;
    assert_eq!(discovery.uri.path(), "/.well-known/openid-configuration");
    discovery.json(json!({
        "authorization_endpoint": format!("{}/authorize", issuer.origin),
        "token_endpoint": format!("{}/token", issuer.origin),
        "userinfo_endpoint": format!("{}/userinfo", issuer.origin),
        "introspection_endpoint": format!("{}/introspect", issuer.origin),
    }));
    for _ in 0..COUNT {
        introspect(&mut issuer).await.json(valid());
    }
    assert!(started.elapsed() > crate::auth::identity_retry::DEADLINE + HEADER_BUDGET);
    for request in requests {
        assert_eq!(
            request.await.unwrap().unwrap().status(),
            StatusCode::CREATED
        );
    }
    assert_eq!(creates.load(Ordering::SeqCst), COUNT);
    assert_eq!(issuer.count(), COUNT + 1);
}

#[tokio::test]
async fn a_valid_identity_retry_can_finish_after_the_read_handler_budget() {
    let mut issuer = Peer::start().await;
    let detail = ProtectedRequest::start(&mut issuer, false).await;
    complete_throttled_verification(&mut issuer, detail.issued, valid()).await;
    let response = detail.finish(StatusCode::OK, 1).await;
    assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "reader");
    assert_eq!(issuer.count(), 3);
}

async fn complete_throttled_verification(
    issuer: &mut Peer,
    issued: Instant,
    result: serde_json::Value,
) {
    introspect(issuer)
        .await
        .respond_with_headers(429, &[("retry-after", "1")]);
    let retry = introspect(issuer).await;
    // Hold the actual second exchange across the old outer cutoff for every jitter sample.
    tokio::time::sleep_until(issued + Duration::from_millis(1650)).await;
    retry.json(result);
}

#[tokio::test]
async fn a_slow_verified_reader_is_cancelled_within_its_handler_budget() {
    let mut issuer = Peer::start().await;
    let detail = ProtectedRequest::start(&mut issuer, true).await;
    introspect(&mut issuer).await.json(valid());
    tokio::time::timeout(Duration::from_secs(1), detail.entered.notified())
        .await
        .unwrap();
    tokio::time::pause();
    tokio::time::advance(inventory::HEADER_BUDGET).await;
    tokio::task::yield_now().await;
    let response = tokio::time::timeout(
        Duration::from_millis(200),
        detail.finish(StatusCode::SERVICE_UNAVAILABLE, 1),
    )
    .await
    .unwrap();
    assert_eq!(response.headers()["retry-after"], "1");
    let body = to_bytes(response.into_body(), 128).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        json!({"status":"not-ready", "reason":"deadline"})
    );
    assert_eq!(issuer.count(), 2);
}

#[tokio::test]
async fn an_inactive_identity_cannot_enter_the_detail_reader() {
    let mut issuer = Peer::start().await;
    let detail = ProtectedRequest::start(&mut issuer, false).await;
    introspect(&mut issuer)
        .await
        .json(json!({"active": false, "sub": "reader"}));
    detail.finish(StatusCode::UNAUTHORIZED, 0).await;
    assert_eq!(issuer.count(), 2);
}

#[tokio::test(start_paused = true)]
async fn late_read_dispatch_cannot_extend_the_absolute_header_deadline() {
    let gate = Gate::new();
    let auth = auth::test_support::contract_auth(
        crate::auth::http_projection::PROJECTION,
        "http://identity.invalid",
    );
    let router = gate.router_for(auth.fixture_mode());
    let recorder = ActivityRecorder::new(ActivityService::new(Arc::new(
        ingress::tests::Store::default(),
    )));
    let reader = Arc::new(Semaphore::new(1));
    let handler_permit = reader.clone();
    let app = Router::new()
        .route(
            "/api/v1/agent-lifecycle/{id}",
            get(move || async move {
                let _held = handler_permit.acquire().await.unwrap();
                std::future::pending::<StatusCode>().await
            }),
        )
        .layer(from_fn_with_state(recorder, crate::activity::record))
        .layer(axum::middleware::from_fn(
            |req: Request, next: axum::middleware::Next| async move {
                tokio::time::sleep(Duration::from_millis(3500)).await;
                next.run(req).await
            },
        ));
    let dependency = super::super::Dependency::default();
    dependency.checked(Instant::now(), true);
    let generation = Generation::new(app, None, None, Some(dependency));
    assert!(gate.publish(generation.clone()));
    let started = Instant::now();
    let req = Request::head("/api/v1/agent-lifecycle/agt_fixture")
        .body(Body::empty())
        .unwrap();
    let reply = tokio::spawn(router.oneshot(req));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(3501)).await;
    tokio::task::yield_now().await;
    assert_eq!(reader.available_permits(), 0);
    assert_eq!(
        reply.await.unwrap().unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(started.elapsed(), inventory::HEADER_BUDGET);
    generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
    assert_eq!(reader.available_permits(), 1);
}

#[tokio::test]
async fn create_can_finish_one_verified_request_after_a_provider_throttle() {
    let mut issuer = Peer::start().await;
    let create = ProtectedRequest::issue(&mut issuer, false, Method::POST, "/api/v1/agents").await;
    complete_throttled_verification(&mut issuer, create.issued, valid()).await;
    let response = create.finish(StatusCode::OK, 1).await;
    assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "reader");
    assert_eq!(issuer.count(), 3);
}

#[tokio::test]
async fn a_verified_create_can_use_the_remaining_request_budget_once() {
    let mut issuer = Peer::start().await;
    let create = ProtectedRequest::issue(&mut issuer, true, Method::POST, "/api/v1/agents").await;
    introspect(&mut issuer).await.json(valid());
    tokio::time::timeout(Duration::from_secs(1), create.entered.notified())
        .await
        .unwrap();
    tokio::time::pause();
    tokio::time::advance(HEADER_BUDGET + Duration::from_millis(100)).await;
    tokio::task::yield_now().await;
    assert!(!create.reply.is_finished());
    create.release.notify_one();
    let response = create.finish(StatusCode::OK, 1).await;
    assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "reader");
    assert_eq!(issuer.count(), 2);
}

#[tokio::test]
async fn a_disconnected_create_cannot_dispatch_after_verification() {
    let mut issuer = Peer::start().await;
    let create = ProtectedRequest::issue(&mut issuer, false, Method::POST, "/api/v1/agents").await;
    let verification = introspect(&mut issuer).await;
    create.reply.abort();
    assert!(create.reply.await.unwrap_err().is_cancelled());
    verification.json(valid());
    let _all = tokio::time::timeout(
        Duration::from_secs(1),
        create.gate.bounded.acquire_many(BOUNDED_REQUESTS as u32),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(create.reads.load(Ordering::SeqCst), 0);
    assert_eq!(create.reader.available_permits(), 1);
}

#[tokio::test]
async fn a_verified_create_returns_its_original_result_when_commit_overlaps_admission_deadline() {
    let mut issuer = Peer::start().await;
    let create = ProtectedRequest::issue(&mut issuer, true, Method::POST, "/api/v1/agents").await;
    introspect(&mut issuer).await.json(valid());
    tokio::time::timeout(Duration::from_secs(1), create.entered.notified())
        .await
        .unwrap();
    tokio::time::pause();
    tokio::time::advance(
        crate::auth::identity_retry::DEADLINE + HEADER_BUDGET + Duration::from_millis(100),
    )
    .await;
    tokio::task::yield_now().await;
    assert!(!create.reply.is_finished());
    create.release.notify_one();
    create.finish(StatusCode::OK, 1).await;
}

#[tokio::test]
async fn a_verified_create_keeps_custody_after_its_handler_deadline() {
    let mut issuer = Peer::start().await;
    let create = ProtectedRequest::issue(&mut issuer, true, Method::POST, "/api/v1/agents").await;
    introspect(&mut issuer).await.json(valid());
    tokio::time::timeout(Duration::from_secs(1), create.entered.notified())
        .await
        .unwrap();
    tokio::time::pause();
    let deadline = create.issued + inventory::HEADER_BUDGET;
    let response = tokio::time::timeout_at(deadline + Duration::from_millis(200), create.reply)
        .await
        .unwrap()
        .unwrap();
    assert!(Instant::now() >= deadline);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()["retry-after"], "1");
    assert_eq!(create.reader.available_permits(), 0);
    assert_eq!(
        create.gate.bounded.available_permits(),
        BOUNDED_REQUESTS - 1
    );
    create.release.notify_one();
    let _all = tokio::time::timeout(
        Duration::from_secs(1),
        create.gate.bounded.acquire_many(BOUNDED_REQUESTS as u32),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(create.reader.available_permits(), 1);
    assert_eq!(create.reads.load(Ordering::SeqCst), 1);
    let rows = create.store.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].actor, Some(SubjectId::new("reader")));
    assert_eq!(rows[0].detail.get(DetailKey::HttpStatus), Some("200"));
    assert_eq!(issuer.count(), 2);
}

#[tokio::test]
async fn receipt_lookup_refuses_an_independent_bearer_before_contacting_the_issuer() {
    let issuer = Peer::start().await;
    let lookup = ProtectedRequest::begin(
        &issuer,
        false,
        Method::POST,
        layer1_public::rest::creation_outcomes::LOOKUP_PATH,
    );
    lookup.finish(StatusCode::FORBIDDEN, 0).await;
    assert_eq!(issuer.count(), 0);
}

#[tokio::test]
async fn an_inactive_retry_after_the_old_header_deadline_still_refuses_the_read() {
    let mut issuer = Peer::start().await;
    let detail = ProtectedRequest::start(&mut issuer, false).await;
    complete_throttled_verification(
        &mut issuer,
        detail.issued,
        json!({"active": false, "sub": "reader"}),
    )
    .await;
    detail.finish(StatusCode::UNAUTHORIZED, 0).await;
    assert_eq!(issuer.count(), 3);
}
