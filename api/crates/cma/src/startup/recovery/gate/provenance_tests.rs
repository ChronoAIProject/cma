use super::*;
use axum::{
    body::to_bytes,
    http::{header::RETRY_AFTER, StatusCode},
    routing::{any, get},
};
use tokio::sync::Notify;
use tokio::time::{advance, sleep};

const INVENTORY: &str = "/api/v1/agents/provenance?limit=50";

struct Fixture {
    gate: Gate,
    router: Router,
    generation: Arc<Generation>,
    dependency: super::super::Dependency,
}

impl Fixture {
    fn new(router: Router) -> Self {
        let gate = Gate::new();
        let dependency = super::super::Dependency::default();
        dependency.checked(Instant::now(), true);
        let generation = Generation::new(router, None, None, Some(dependency.clone()));
        let router = gate.router();
        assert!(gate.publish(generation.clone()));
        Self {
            gate,
            router,
            generation,
            dependency,
        }
    }

    async fn request(&self, method: Method, path: &str) -> Response {
        self.router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
    }
}

async fn assert_unavailable(response: Response, reason: &str) {
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[RETRY_AFTER], "1");
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["reason"], reason);
}

#[tokio::test(start_paused = true)]
async fn healthy_provenance_get_and_head_reach_headers_after_4_2_seconds() {
    let fixture = Fixture::new(Router::new().route(
        provenance::PATH,
        get(|| async {
            sleep(Duration::from_millis(4200)).await;
            "inventory"
        }),
    ));
    for method in [Method::GET, Method::HEAD] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        let response = fixture.request(method.clone(), INVENTORY).await;
        assert_eq!(started.elapsed(), Duration::from_millis(4200));
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            body,
            if method == Method::GET {
                "inventory"
            } else {
                ""
            }
        );
    }
}

#[tokio::test(start_paused = true)]
async fn ordinary_covered_routes_keep_their_deadline_and_other_methods_skip_the_sublimit() {
    let slow = || async {
        sleep(Duration::from_millis(1600)).await;
        StatusCode::OK
    };
    let lookup = layer1_public::rest::creation_outcomes::LOOKUP_PATH;
    let fixture = Fixture::new(
        Router::new()
            .route("/api/v1/agents", any(slow))
            .route("/api/v1/sandboxes", get(slow))
            .route("/api/v1/agents/{id}", get(slow))
            .route("/api/v1/agent-lifecycle/{id}", get(slow))
            .route(lookup, any(slow))
            .route(provenance::PATH, any(slow)),
    );
    for (method, path) in [
        (Method::GET, "/api/v1/agents"),
        (Method::HEAD, "/api/v1/sandboxes"),
        (Method::GET, "/api/v1/agents/example"),
        (Method::GET, "/api/v1/agents/provenance-other"),
        (Method::GET, "/api/v1/agent-lifecycle/example"),
        (Method::POST, "/api/v1/agents"),
        (Method::POST, lookup),
    ] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        let response = fixture.request(method, path).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(started.elapsed(), HEADER_BUDGET);
    }
    let all_provenance = fixture
        .gate
        .provenance
        .acquire_many(provenance::REQUEST_LIMIT as u32)
        .await
        .unwrap();
    fixture.dependency.checked(Instant::now(), true);
    assert_eq!(
        fixture.request(Method::POST, INVENTORY).await.status(),
        StatusCode::OK
    );
    drop(all_provenance);
}

#[tokio::test(start_paused = true)]
async fn deadline_wins_at_eight_seconds_even_when_handler_is_ready() {
    let fixture = Fixture::new(Router::new().route(
        provenance::PATH,
        get(|| async {
            sleep(Duration::from_secs(8)).await;
            StatusCode::OK
        }),
    ));
    let started = Instant::now();
    let mut response = Box::pin(fixture.request(Method::GET, INVENTORY));
    assert!(futures_util::poll!(&mut response).is_pending());
    tokio::task::yield_now().await;
    advance(Duration::from_secs(4)).await;
    fixture.dependency.checked(Instant::now(), true);
    advance(Duration::from_secs(4)).await;
    tokio::task::yield_now().await;
    assert_eq!(fixture.gate.provenance.available_permits(), 16);
    assert_unavailable(response.await, "deadline").await;
    assert_eq!(started.elapsed(), Duration::from_secs(8));
}

#[tokio::test(start_paused = true)]
async fn stalled_provenance_keeps_both_slots_and_generation_custody_after_timeout() {
    let complete = Arc::new(Notify::new());
    let handler = complete.clone();
    let fixture = Fixture::new(Router::new().route(
        provenance::PATH,
        get(move || async move {
            handler.notified().await;
            StatusCode::OK
        }),
    ));
    let started = Instant::now();
    let mut response = Box::pin(fixture.request(Method::GET, INVENTORY));
    assert!(futures_util::poll!(&mut response).is_pending());
    advance(Duration::from_secs(4)).await;
    fixture.dependency.checked(Instant::now(), true);
    assert_unavailable(response.await, "deadline").await;
    assert_eq!(started.elapsed(), Duration::from_secs(8));
    assert_eq!(fixture.gate.provenance.available_permits(), 15);
    assert_eq!(fixture.gate.bounded.available_permits(), 63);
    fixture.gate.withdraw();
    assert!(fixture.generation.join(Instant::now()).await.is_err());
    complete.notify_one();
    fixture
        .generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
    assert_eq!(fixture.gate.provenance.available_permits(), 16);
    assert_eq!(fixture.gate.bounded.available_permits(), 64);
}

#[tokio::test(start_paused = true)]
async fn extended_wait_refuses_loss_expiry_drain_and_a_healthy_successor() {
    for reason in ["store", "expiry", "draining", "startup"] {
        let fixture = Fixture::new(Router::new().route(
            provenance::PATH,
            get(|| async {
                sleep(Duration::from_secs(7)).await;
                StatusCode::OK
            }),
        ));
        let mut response = Box::pin(fixture.request(Method::GET, INVENTORY));
        assert!(futures_util::poll!(&mut response).is_pending());
        advance(Duration::from_secs(2)).await;
        assert!(futures_util::poll!(&mut response).is_pending());
        let mut limit = Duration::from_millis(100);
        let expected = match reason {
            "store" => {
                fixture.dependency.connectivity_lost();
                "store"
            }
            "expiry" => {
                limit = Duration::from_secs(3);
                "store"
            }
            "draining" => {
                fixture.gate.close();
                "draining"
            }
            _ => {
                fixture.gate.withdraw();
                let successor = Generation::new(
                    Router::new().route(provenance::PATH, get(|| async { StatusCode::OK })),
                    None,
                    None,
                    Some(fixture.dependency.clone()),
                );
                assert!(fixture.gate.publish(successor));
                assert_eq!(
                    fixture.request(Method::GET, INVENTORY).await.status(),
                    StatusCode::OK
                );
                "startup"
            }
        };
        let changed = Instant::now();
        assert_unavailable(response.await, expected).await;
        assert!(changed.elapsed() <= limit);
    }
}

#[tokio::test(start_paused = true)]
async fn provenance_saturation_and_disconnect_leave_shared_capacity_for_other_requests() {
    let started = Arc::new(Semaphore::new(0));
    let complete = Arc::new(Notify::new());
    let handler_started = started.clone();
    let handler_complete = complete.clone();
    let fixture = Fixture::new(
        Router::new()
            .route(
                provenance::PATH,
                get(move || async move {
                    let done = handler_complete.notified();
                    tokio::pin!(done);
                    done.as_mut().enable();
                    handler_started.add_permits(1);
                    done.await;
                    StatusCode::OK
                }),
            )
            .route("/api/v1/agents", get(|| async { StatusCode::OK })),
    );
    let methods = (0..provenance::REQUEST_LIMIT).map(|_| {
        let fixture = &fixture;
        Box::pin(fixture.request(Method::GET, INVENTORY))
    });
    let mut responses: Vec<_> = methods.collect();
    for response in &mut responses {
        assert!(futures_util::poll!(&mut *response).is_pending());
    }
    started
        .acquire_many(provenance::REQUEST_LIMIT as u32)
        .await
        .unwrap()
        .forget();
    drop(responses);
    assert_eq!(fixture.gate.provenance.available_permits(), 0);
    assert_eq!(fixture.gate.bounded.available_permits(), 48);
    assert_unavailable(fixture.request(Method::GET, INVENTORY).await, "capacity").await;
    assert_eq!(
        fixture
            .request(Method::GET, "/api/v1/agents")
            .await
            .status(),
        StatusCode::OK
    );
    fixture.gate.withdraw();
    assert!(fixture.generation.join(Instant::now()).await.is_err());
    complete.notify_waiters();
    fixture
        .generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
    assert_eq!(fixture.gate.provenance.available_permits(), 16);
    assert_eq!(fixture.gate.bounded.available_permits(), 64);
}

#[tokio::test(start_paused = true)]
async fn shared_capacity_refusal_returns_the_partially_acquired_provenance_slot() {
    let fixture = Fixture::new(
        Router::new().route(provenance::PATH, get(|| async { StatusCode::UNAUTHORIZED })),
    );
    let all_shared = fixture
        .gate
        .bounded
        .acquire_many(BOUNDED_REQUESTS as u32)
        .await
        .unwrap();
    assert_unavailable(fixture.request(Method::GET, INVENTORY).await, "capacity").await;
    assert_eq!(fixture.gate.provenance.available_permits(), 16);
    drop(all_shared);
    assert_eq!(
        fixture.request(Method::GET, INVENTORY).await.status(),
        StatusCode::UNAUTHORIZED
    );
    fixture.gate.withdraw();
    assert_unavailable(fixture.request(Method::GET, INVENTORY).await, "startup").await;
}
