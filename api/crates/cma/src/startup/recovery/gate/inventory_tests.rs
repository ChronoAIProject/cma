use super::*;
use axum::{
    body::to_bytes,
    http::{header::RETRY_AFTER, StatusCode},
    routing::{any, get},
};
use tokio::sync::Notify;
use tokio::time::{advance, sleep};

const AGENTS_PATH: &str = "/api/v1/agents";
const PROVENANCE_PATH: &str = "/api/v1/agents/provenance";
const SANDBOX_PATH: &str = "/api/v1/sandboxes";
const AGENTS_PAGE: &str = "/api/v1/agents?limit=50";
const PROVENANCE_PAGE: &str = "/api/v1/agents/provenance?limit=50";
const SANDBOX_PAGE: &str = "/api/v1/sandboxes?limit=100&exclude_retired=true";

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
    assert_unavailable_for(&Method::GET, response, reason).await;
}

async fn assert_unavailable_for(method: &Method, response: Response, reason: &str) {
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[RETRY_AFTER], "1");
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    if *method == Method::HEAD {
        assert!(bytes.is_empty());
    } else {
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["reason"], reason);
    }
}

#[test]
fn inventory_route_reexport_preserves_function_item_identity() {
    fn same<T>(_: T, _: T) {}

    same(
        inventory::route::<Body>,
        cma_agent_manager::inventory_route::<Body>,
    );
}

#[test]
fn inventory_route_matches_only_exact_inventory_get_and_head_paths() {
    let route: fn(&Request) -> Option<&'static str> = inventory::route;
    let route_for = |method: Method, uri: &str| {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        route(&request)
    };
    for (method, uri, expected) in [
        (Method::GET, AGENTS_PATH, Some(AGENTS_PATH)),
        (Method::HEAD, AGENTS_PATH, Some(AGENTS_PATH)),
        (Method::GET, AGENTS_PAGE, Some(AGENTS_PATH)),
        (Method::HEAD, AGENTS_PAGE, Some(AGENTS_PATH)),
        (Method::GET, PROVENANCE_PATH, Some(PROVENANCE_PATH)),
        (Method::HEAD, PROVENANCE_PAGE, Some(PROVENANCE_PATH)),
        (Method::GET, SANDBOX_PATH, Some(SANDBOX_PATH)),
        (Method::HEAD, SANDBOX_PAGE, Some(SANDBOX_PATH)),
        (Method::POST, AGENTS_PATH, None),
        (Method::DELETE, AGENTS_PATH, None),
        (Method::OPTIONS, SANDBOX_PAGE, None),
        (Method::from_bytes(b"get").unwrap(), AGENTS_PATH, None),
        (Method::from_bytes(b"Head").unwrap(), PROVENANCE_PATH, None),
        (Method::GET, "/api/v1/%61gents", None),
        (Method::HEAD, "/api/v1/Agents", None),
        (
            Method::GET,
            "/api/v1/sandboxes?path=/api/v1/agents",
            Some(SANDBOX_PATH),
        ),
        (
            Method::HEAD,
            "https://fixture.example/api/v1/agents?limit=1",
            Some(AGENTS_PATH),
        ),
        (Method::GET, "/api/v1/agents/", None),
        (Method::GET, "/api/v1/agents/agt_1", None),
        (Method::HEAD, "/api/v1/agents/agt_1", None),
        (Method::GET, "/api/v1/agents/agt_1/events", None),
        (Method::GET, "/api/v1/agents/provenance-other", None),
        (Method::GET, "/api/v1/agents/provenance/extra", None),
        (Method::POST, PROVENANCE_PATH, None),
        (Method::POST, SANDBOX_PATH, None),
        (Method::GET, "/api/v1/sandboxes/sbx_1", None),
    ] {
        assert_eq!(route_for(method.clone(), uri), expected, "{method} {uri}");
    }
}

#[tokio::test(start_paused = true)]
async fn healthy_inventory_get_and_head_reach_headers_after_4_2_seconds() {
    let slow_inventory = || async {
        sleep(Duration::from_millis(4200)).await;
        "inventory"
    };
    let fixture = Fixture::new(
        Router::new()
            .route(AGENTS_PATH, get(slow_inventory))
            .route(PROVENANCE_PATH, get(slow_inventory))
            .route(SANDBOX_PATH, get(slow_inventory)),
    );
    for path in [
        AGENTS_PATH,
        AGENTS_PAGE,
        PROVENANCE_PAGE,
        SANDBOX_PATH,
        SANDBOX_PAGE,
        "/api/v1/sandboxes?status=retired&limit=100",
        "/api/v1/sandboxes?limit=1&cursor=sbx_fixture",
        "/api/v1/sandboxes?status=active&limit=1",
    ] {
        for method in [Method::GET, Method::HEAD] {
            let started = Instant::now();
            fixture.dependency.checked(started, true);
            let response = fixture.request(method.clone(), path).await;
            assert_eq!(started.elapsed(), Duration::from_millis(4200));
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            let expected = if method == Method::GET {
                "inventory"
            } else {
                ""
            };
            assert_eq!(body, expected);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn creates_keep_their_deadline_and_details_skip_the_list_sublimit() {
    let slow = || async {
        sleep(Duration::from_millis(1600)).await;
        StatusCode::OK
    };
    let lookup = layer1_public::rest::creation_outcomes::LOOKUP_PATH;
    let fixture = Fixture::new(
        Router::new()
            .route(AGENTS_PATH, any(slow))
            .route(SANDBOX_PATH, any(slow))
            .route("/api/v1/sandboxes/{id}", get(slow))
            .route("/api/v1/agents/{id}", get(slow))
            .route("/api/v1/agents/{id}/events", get(slow))
            .route("/api/v1/agent-lifecycle/{id}", get(slow))
            .route(lookup, any(slow))
            .route(PROVENANCE_PATH, any(slow)),
    );
    for (method, path) in [(Method::POST, AGENTS_PATH), (Method::POST, lookup)] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        let response = fixture.request(method, path).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(started.elapsed(), HEADER_BUDGET);
    }
    let all_inventory = fixture
        .gate
        .inventory
        .acquire_many(inventory::REQUEST_LIMIT as u32)
        .await
        .unwrap();
    for (method, path) in [
        (Method::DELETE, AGENTS_PATH),
        (Method::GET, "/api/v1/agents/agt_1"),
        (Method::HEAD, "/api/v1/agents/agt_1"),
        (Method::GET, "/api/v1/agents/example"),
        (Method::GET, "/api/v1/agents/provenance-other"),
        (Method::GET, "/api/v1/agent-lifecycle/example"),
        (Method::GET, "/api/v1/agents/agt_1/events"),
        (Method::POST, PROVENANCE_PAGE),
        (Method::POST, SANDBOX_PATH),
        (Method::GET, "/api/v1/sandboxes/example"),
    ] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        assert_eq!(fixture.request(method, path).await.status(), StatusCode::OK);
        assert_eq!(started.elapsed(), Duration::from_millis(1600));
    }
    drop(all_inventory);
}

#[tokio::test(start_paused = true)]
async fn deadline_wins_at_eight_seconds_even_when_handler_is_ready() {
    let at_deadline = || async {
        sleep(Duration::from_secs(8)).await;
        StatusCode::OK
    };
    let fixture = Fixture::new(
        Router::new()
            .route(AGENTS_PATH, get(at_deadline))
            .route(PROVENANCE_PATH, get(at_deadline)),
    );
    for (method, path) in [
        (Method::GET, AGENTS_PAGE),
        (Method::HEAD, AGENTS_PATH),
        (Method::GET, PROVENANCE_PAGE),
    ] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        let mut response = Box::pin(fixture.request(method.clone(), path));
        assert!(futures_util::poll!(&mut response).is_pending());
        tokio::task::yield_now().await;
        advance(Duration::from_secs(4)).await;
        fixture.dependency.checked(Instant::now(), true);
        advance(Duration::from_secs(4)).await;
        tokio::task::yield_now().await;
        assert_eq!(fixture.gate.inventory.available_permits(), 64);
        assert_unavailable_for(&method, response.await, "deadline").await;
        assert_eq!(started.elapsed(), Duration::from_secs(8));
    }
}

#[tokio::test(start_paused = true)]
async fn stalled_inventory_keeps_both_slots_and_generation_custody_after_timeout() {
    for (route, page) in [
        (AGENTS_PATH, AGENTS_PAGE),
        (PROVENANCE_PATH, PROVENANCE_PAGE),
    ] {
        let complete = Arc::new(Notify::new());
        let handler = complete.clone();
        let fixture = Fixture::new(Router::new().route(
            route,
            get(move || async move {
                handler.notified().await;
                StatusCode::OK
            }),
        ));
        let started = Instant::now();
        let mut response = Box::pin(fixture.request(Method::GET, page));
        assert!(futures_util::poll!(&mut response).is_pending());
        advance(Duration::from_secs(4)).await;
        fixture.dependency.checked(Instant::now(), true);
        assert_unavailable(response.await, "deadline").await;
        assert_eq!(started.elapsed(), Duration::from_secs(8));
        assert_eq!(fixture.gate.inventory.available_permits(), 63);
        assert_eq!(fixture.gate.bounded.available_permits(), 127);
        fixture.gate.withdraw();
        assert!(fixture.generation.join(Instant::now()).await.is_err());
        complete.notify_one();
        fixture
            .generation
            .join(Instant::now() + Duration::from_millis(10))
            .await
            .unwrap();
        assert_eq!(fixture.gate.inventory.available_permits(), 64);
        assert_eq!(fixture.gate.bounded.available_permits(), 128);
    }
}

#[tokio::test(start_paused = true)]
async fn extended_wait_refuses_loss_expiry_drain_and_a_healthy_successor() {
    for (route, page) in [
        (AGENTS_PATH, AGENTS_PAGE),
        (PROVENANCE_PATH, PROVENANCE_PAGE),
    ] {
        for reason in ["store", "expiry", "draining", "startup"] {
            let fixture = Fixture::new(Router::new().route(
                route,
                get(|| async {
                    sleep(Duration::from_secs(7)).await;
                    StatusCode::OK
                }),
            ));
            let mut response = Box::pin(fixture.request(Method::GET, page));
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
                        Router::new().route(route, get(|| async { StatusCode::OK })),
                        None,
                        None,
                        Some(fixture.dependency.clone()),
                    );
                    assert!(fixture.gate.publish(successor));
                    assert_eq!(
                        fixture.request(Method::GET, page).await.status(),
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
}

#[tokio::test(start_paused = true)]
async fn a_hundred_simultaneous_lists_share_capacity_without_refusing_the_second_wave() {
    let read = get(|| async {
        sleep(Duration::from_millis(200)).await;
        StatusCode::OK
    });
    let fixture = Fixture::new(
        Router::new()
            .route(AGENTS_PATH, read.clone())
            .route(SANDBOX_PATH, read.clone())
            .route(PROVENANCE_PATH, read),
    );
    let started = Instant::now();
    let results = futures_util::future::join_all(
        [AGENTS_PAGE, SANDBOX_PAGE, PROVENANCE_PAGE]
            .into_iter()
            .cycle()
            .take(100)
            .map(|path| fixture.request(Method::GET, path)),
    )
    .await;
    assert_eq!(
        results
            .iter()
            .filter(|response| response.status().is_success())
            .count(),
        100
    );
    assert_eq!(started.elapsed(), Duration::from_millis(400));
    assert_eq!(
        fixture.gate.inventory.available_permits(),
        inventory::REQUEST_LIMIT
    );
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
}

#[tokio::test(start_paused = true)]
async fn queued_lists_hold_no_shared_slot_and_cannot_start_after_disconnect_or_withdrawal() {
    let started = Arc::new(AtomicBool::new(false));
    let observed = started.clone();
    let fixture = Fixture::new(Router::new().route(
        AGENTS_PATH,
        get(move || async move {
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            StatusCode::OK
        }),
    ));
    let all = fixture
        .gate
        .inventory
        .acquire_many(inventory::REQUEST_LIMIT as u32)
        .await
        .unwrap();
    let mut cancelled = Box::pin(fixture.request(Method::GET, AGENTS_PATH));
    assert!(futures_util::poll!(&mut cancelled).is_pending());
    drop(cancelled);
    let mut waiting = Box::pin(fixture.request(Method::GET, AGENTS_PATH));
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
    fixture.gate.withdraw();
    drop(all);
    assert_unavailable(waiting.await, "startup").await;
    fixture.generation.join(Instant::now()).await.unwrap();
    assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn mixed_inventory_saturation_and_disconnect_leave_shared_capacity_for_other_requests() {
    let started = Arc::new(Semaphore::new(0));
    let complete = Arc::new(Notify::new());
    let handler_started = started.clone();
    let handler_complete = complete.clone();
    let held_inventory = get(move || async move {
        let done = handler_complete.notified();
        tokio::pin!(done);
        done.as_mut().enable();
        handler_started.add_permits(1);
        done.await;
        StatusCode::OK
    });
    let fixture = Fixture::new(
        Router::new()
            .route(
                AGENTS_PATH,
                held_inventory.clone().post(|| async { StatusCode::OK }),
            )
            .route(PROVENANCE_PATH, held_inventory.clone())
            .route(SANDBOX_PATH, held_inventory)
            .route("/api/v1/agents/{id}", get(|| async { StatusCode::OK })),
    );
    let mut responses: Vec<_> = [AGENTS_PAGE, PROVENANCE_PAGE, SANDBOX_PAGE]
        .into_iter()
        .cycle()
        .take(inventory::REQUEST_LIMIT)
        .map(|path| Box::pin(fixture.request(Method::GET, path)))
        .collect();
    for response in &mut responses {
        assert!(futures_util::poll!(&mut *response).is_pending());
    }
    started
        .acquire_many(inventory::REQUEST_LIMIT as u32)
        .await
        .unwrap()
        .forget();
    drop(responses);
    assert_eq!(fixture.gate.inventory.available_permits(), 0);
    assert_eq!(fixture.gate.bounded.available_permits(), 64);
    for (method, path) in [
        (Method::GET, AGENTS_PAGE),
        (Method::HEAD, AGENTS_PATH),
        (Method::GET, PROVENANCE_PAGE),
        (Method::GET, SANDBOX_PAGE),
    ] {
        let started = Instant::now();
        fixture.dependency.checked(started, true);
        assert_unavailable_for(
            &method,
            fixture.request(method.clone(), path).await,
            "capacity",
        )
        .await;
        assert_eq!(started.elapsed(), HEADER_BUDGET);
    }
    for (method, path) in [
        (Method::POST, AGENTS_PATH),
        (Method::GET, "/api/v1/agents/agt_1"),
    ] {
        assert_eq!(fixture.request(method, path).await.status(), StatusCode::OK);
    }
    fixture.gate.withdraw();
    assert!(fixture.generation.join(Instant::now()).await.is_err());
    complete.notify_waiters();
    fixture
        .generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
    assert_eq!(fixture.gate.inventory.available_permits(), 64);
    assert_eq!(fixture.gate.bounded.available_permits(), 128);
}

#[tokio::test(start_paused = true)]
async fn verified_detail_burst_uses_the_shared_read_deadline() {
    let reader = || async {
        sleep(Duration::from_millis(3100)).await;
        StatusCode::OK
    };
    let activity = crate::activity::ActivityRecorder::new(layer2_core::ActivityService::new(
        Arc::new(crate::activity::ingress::tests::Store::default()),
    ));
    let mut fixture = Fixture::new(
        Router::new()
            .route("/api/v1/agents/{id}", get(reader))
            .route("/api/v1/agent-lifecycle/{id}", get(reader))
            .layer(axum::middleware::from_fn_with_state(
                activity,
                crate::activity::record,
            ))
            .layer(axum::middleware::from_fn(
                |request: Request, next: axum::middleware::Next| async move {
                    sleep(Duration::from_millis(2200)).await;
                    next.run(request).await
                },
            )),
    );
    fixture.router = Router::new()
        .fallback(dispatch)
        .with_state((fixture.gate.clone(), crate::auth::identity_retry::DEADLINE));
    let requests = futures_util::future::join_all((0..16).map(|i| {
        fixture.request(
            Method::GET,
            if i < 12 {
                "/api/v1/agent-lifecycle/example"
            } else {
                "/api/v1/agents/agt_1"
            },
        )
    }));
    let (responses, ()) = tokio::join!(requests, async {
        sleep(Duration::from_secs(3)).await;
        fixture.dependency.checked(Instant::now(), true);
    });
    assert_eq!(
        responses.iter().filter(|r| r.status().is_success()).count(),
        16
    );
    drop(responses);
    fixture.generation.join(Instant::now()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn one_hundred_concurrent_page_opens_and_creates_absorb_a_shared_burst() {
    let slow = || async {
        sleep(Duration::from_millis(200)).await;
        StatusCode::OK
    };
    let fixture = Fixture::new(
        Router::new()
            .route(AGENTS_PATH, get(slow).post(slow))
            .route("/api/v1/agents/{id}", get(slow))
            .route("/api/v1/agent-lifecycle/{id}", get(slow)),
    );
    let started = Instant::now();
    let responses = futures_util::future::join_all((0..100).flat_map(|_| {
        [
            fixture.request(Method::GET, AGENTS_PAGE),
            fixture.request(Method::GET, "/api/v1/agents/agt_1"),
            fixture.request(Method::HEAD, "/api/v1/agent-lifecycle/agt_1"),
            fixture.request(Method::POST, AGENTS_PATH),
        ]
    }))
    .await;
    assert_eq!(
        responses.iter().filter(|r| r.status().is_success()).count(),
        400
    );
    assert!(started.elapsed() < HEADER_BUDGET);
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
    assert_eq!(
        fixture.gate.inventory.available_permits(),
        inventory::REQUEST_LIMIT
    );
}

#[tokio::test(start_paused = true)]
async fn one_hundred_provider_pages_share_the_original_deadline_across_seven_routes() {
    for verification_ms in [450, 950] {
        assert_provider_burst(Duration::from_millis(verification_ms)).await;
    }
}

async fn assert_provider_burst(delay: Duration) {
    // Simulate verification and handler time independently. Session, event
    // head and quota are on the same router but do not consume a shared slot.
    let handler = || async {
        sleep(Duration::from_millis(50)).await;
        StatusCode::OK
    };
    let mut fixture = Fixture::new(
        Router::new()
            .route("/auth/session", get(handler))
            .route("/api/v2/agents/{id}/events/head", get(handler))
            .route("/api/v1/account/quota", get(handler))
            .route(AGENTS_PATH, get(handler).post(handler))
            .route("/api/v1/agents/{id}", get(handler))
            .route("/api/v1/agent-lifecycle/{id}", get(handler))
            .layer(axum::middleware::from_fn(
                move |request: Request, next: axum::middleware::Next| async move {
                    sleep(delay).await;
                    if !PostDispatch::start_if_live(&request) {
                        return unavailable("deadline");
                    }
                    next.run(request).await
                },
            )),
    );
    let verification = crate::auth::identity_retry::DEADLINE;
    fixture.router = Router::new()
        .fallback(dispatch)
        .with_state((fixture.gate.clone(), verification));
    let started = Instant::now();
    let responses = futures_util::future::join_all((0..100).flat_map(|_| {
        [
            fixture.request(Method::GET, "/auth/session"),
            fixture.request(Method::GET, AGENTS_PAGE),
            fixture.request(Method::GET, "/api/v2/agents/agt_1/events/head"),
            fixture.request(Method::GET, "/api/v1/account/quota"),
            fixture.request(Method::GET, "/api/v1/agents/agt_1"),
            fixture.request(Method::HEAD, "/api/v1/agent-lifecycle/agt_1"),
            fixture.request(Method::POST, AGENTS_PATH),
        ]
    }))
    .await;
    assert_eq!(
        responses.iter().filter(|r| r.status().is_success()).count(),
        700
    );
    assert!(started.elapsed() <= verification + HEADER_BUDGET);
    drop(responses);
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
    assert_eq!(
        fixture.gate.inventory.available_permits(),
        inventory::REQUEST_LIMIT
    );
    fixture.generation.join(Instant::now()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn late_slot_release_cannot_start_a_create_after_its_deadline() {
    let started = Arc::new(AtomicBool::new(false));
    let observed = started.clone();
    let fixture = Fixture::new(Router::new().route(
        AGENTS_PATH,
        any(move || async move {
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            StatusCode::OK
        }),
    ));
    let held = fixture
        .gate
        .bounded
        .acquire_many(BOUNDED_REQUESTS as u32)
        .await
        .unwrap();
    let mut queued = Box::pin(fixture.request(Method::POST, AGENTS_PATH));
    assert!(futures_util::poll!(&mut queued).is_pending());
    advance(HEADER_BUDGET).await;
    drop(held);
    assert_unavailable(queued.await, "capacity").await;
    fixture.generation.join(Instant::now()).await.unwrap();
    assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
}

#[tokio::test(start_paused = true)]
async fn delayed_authorization_cannot_start_an_expired_or_disconnected_create() {
    for disconnect in [false, true] {
        let entered = Arc::new(Notify::new());
        let signal = entered.clone();
        let created = Arc::new(AtomicBool::new(false));
        let observed = created.clone();
        let verification = crate::auth::identity_retry::DEADLINE;
        let mut fixture = Fixture::new(Router::new().route(
            AGENTS_PATH,
            any(move |request: Request| async move {
                signal.notify_one();
                sleep(verification).await;
                if !PostDispatch::start_if_live(&request) {
                    return unavailable("deadline");
                }
                observed.store(true, std::sync::atomic::Ordering::SeqCst);
                Response::new(Body::empty())
            }),
        ));
        fixture.router = Router::new()
            .fallback(dispatch)
            .with_state((fixture.gate.clone(), verification));
        let started = Instant::now();
        let all = fixture
            .gate
            .bounded
            .acquire_many(BOUNDED_REQUESTS as u32)
            .await
            .unwrap();
        let mut queued = Box::pin(fixture.request(Method::POST, AGENTS_PATH));
        assert!(futures_util::poll!(&mut queued).is_pending());
        if !disconnect {
            advance(HEADER_BUDGET).await;
        }
        drop(all);
        assert!(futures_util::poll!(&mut queued).is_pending());
        entered.notified().await;
        if disconnect {
            drop(queued);
        } else {
            assert_unavailable(queued.await, "deadline").await;
            assert_eq!(started.elapsed(), verification + HEADER_BUDGET);
        }
        fixture
            .generation
            .join(started + verification + HEADER_BUDGET + Duration::from_millis(1))
            .await
            .unwrap();
        assert!(!created.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
    }
}

#[tokio::test(start_paused = true)]
async fn queued_creates_do_not_run_after_disconnect_or_withdrawal() {
    let started = Arc::new(AtomicBool::new(false));
    let observed = started.clone();
    let fixture = Fixture::new(Router::new().route(
        AGENTS_PATH,
        any(move || async move {
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            StatusCode::OK
        }),
    ));
    let all = fixture
        .gate
        .bounded
        .acquire_many(BOUNDED_REQUESTS as u32)
        .await
        .unwrap();
    let mut cancelled = Box::pin(fixture.request(Method::POST, AGENTS_PATH));
    assert!(futures_util::poll!(&mut cancelled).is_pending());
    drop(cancelled);
    let mut queued = Box::pin(fixture.request(Method::POST, AGENTS_PATH));
    assert!(futures_util::poll!(&mut queued).is_pending());
    fixture.gate.withdraw();
    assert_unavailable(queued.await, "startup").await;
    drop(all);
    tokio::task::yield_now().await;
    assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(fixture.gate.bounded.available_permits(), BOUNDED_REQUESTS);
}

#[tokio::test(start_paused = true)]
async fn shared_capacity_refusal_returns_the_partially_acquired_inventory_slot() {
    let fixture = Fixture::new(
        Router::new().route(PROVENANCE_PATH, get(|| async { StatusCode::UNAUTHORIZED })),
    );
    let all_shared = fixture
        .gate
        .bounded
        .acquire_many(BOUNDED_REQUESTS as u32)
        .await
        .unwrap();
    assert_unavailable(
        fixture.request(Method::GET, PROVENANCE_PAGE).await,
        "capacity",
    )
    .await;
    assert_eq!(fixture.gate.inventory.available_permits(), 64);
    drop(all_shared);
    assert_eq!(
        fixture.request(Method::GET, PROVENANCE_PAGE).await.status(),
        StatusCode::UNAUTHORIZED
    );
    fixture.gate.withdraw();
    assert_unavailable(
        fixture.request(Method::GET, PROVENANCE_PAGE).await,
        "startup",
    )
    .await;
}

#[tokio::test]
async fn quarantine_router_keeps_its_own_discovery_and_readiness_responses() {
    let gate = Gate::new();
    let app = gate.router();
    let generation = Generation::new(
        Router::new()
            .route("/api/v1/conformance", get(|| async { "discovery" }))
            .route("/ready", get(|| async { StatusCode::SERVICE_UNAVAILABLE })),
        None,
        None,
        None,
    );
    assert!(gate.publish(generation));
    assert_eq!(
        app.clone()
            .oneshot(
                Request::get("/api/v1/conformance")
                    .body(Body::empty())
                    .unwrap()
            )
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.oneshot(Request::get("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[test]
fn withdrawing_or_closing_a_generation_drains_its_standalone_router() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, OwnershipError, PROTOCOL_VERSION,
    };

    for stop_process in [false, true] {
        let now = Instant::now();
        let member = Member {
            instance_id: "local".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://example.invalid".into(),
            expires_at_ms: 10_000,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        };
        let (router, routing) = DispatchRouting::standalone(member.instance_id.clone());
        let mut sample = ConfirmedMembership {
            sequence: 1,
            routing_generation: 1,
            membership: Membership {
                now_ms: 1,
                members: vec![member],
            },
            sample_started_at: now,
            valid_until: now + Duration::from_secs(8),
        };
        router
            .replace_membership(&MembershipUpdate::Confirmed(sample.clone()), now)
            .unwrap();
        let gate = Gate::new();
        let service = Generation::new(Router::new(), None, None, None)
            .with_execution((1, std::time::Instant::now()), router.clone());
        assert!(gate.publish(service));
        assert!(routing.snapshot(now).is_some());
        if stop_process {
            gate.close();
        } else {
            gate.withdraw();
        }
        assert!(routing.snapshot(now).is_none());
        sample.sequence += 1;
        assert!(matches!(
            router.replace_membership(&MembershipUpdate::Confirmed(sample), now),
            Err(OwnershipError::Stale)
        ));
        assert_eq!(gate.stopping(), stop_process);
    }
}
