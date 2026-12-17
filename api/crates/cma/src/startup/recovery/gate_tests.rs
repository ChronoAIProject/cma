use super::*;
use axum::{
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use tokio::sync::Notify;

async fn request(app: &Router, path: &str) -> Response {
    app.clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn recovery_refuses_reads_and_writes_before_dispatch_without_replaying_them() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let gate = Gate::new();
    let app = gate.router();
    let calls = Arc::new(AtomicUsize::new(0));
    let generation = || {
        let calls = calls.clone();
        let handler = move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async { StatusCode::OK }
        };
        Generation::new(Router::new().fallback(handler), None, None, None)
    };
    let read_path = "/api/v2/agents/a/responses/r/controls";
    for reason in ["startup", "withdrawn"] {
        assert_eq!(gate.admit(false).err(), Some(reason));
        for (method, path) in [(Method::GET, read_path), (Method::POST, "/api/v1/agents")] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "1");
            let body = axum::body::to_bytes(response.into_body(), 256)
                .await
                .unwrap();
            assert_eq!(
                body.as_ref(),
                br#"{"status":"not-ready","reason":"startup"}"#
            );
        }
        assert!(gate.publish(generation()));
        tokio::task::yield_now().await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        gate.withdraw();
    }
    assert!(gate.publish(generation()));
    assert_eq!(request(&app, read_path).await.status(), StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    gate.close();
    assert!(!gate.publish(generation()));
}

#[tokio::test(start_paused = true)]
async fn a_probe_in_flight_during_loss_cannot_reopen_admission() {
    let gate = Gate::new();
    let app = gate.router();
    let dependency = super::super::Dependency::default();
    let started = Instant::now();
    dependency.checked(started, true);
    let generation = Generation::new(
        Router::new().route("/api/v1/sandboxes", get(|| async { "ok" })),
        None,
        None,
        Some(dependency.clone()),
    );
    assert!(gate.publish(generation.clone()));
    assert_eq!(
        request(&app, "/api/v1/sandboxes").await.status(),
        StatusCode::OK
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    dependency.connectivity_lost();
    dependency.checked(started, true);
    assert_eq!(
        request(&app, "/api/v1/sandboxes").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    dependency.checked(Instant::now(), true);
    assert_eq!(
        request(&app, "/api/v1/sandboxes").await.status(),
        StatusCode::OK
    );
    gate.close();
    assert!(!gate.publish(generation));
    assert_eq!(
        request(&app, "/api/v1/sandboxes").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test(start_paused = true)]
async fn expired_details_release_the_reader_and_settle_one_verified_attempt() {
    use crate::activity::{ingress, ActivityRecorder};
    use cma_am_auth::request_audit::{self, Credential, VerifiedActor};
    use layer2_core::{ActivityChannel, ActivityOutcome, ActivityService, DetailKey, SubjectId};

    let gate = Gate::new();
    let dependency = super::super::Dependency::default();
    let store = Arc::new(ingress::tests::Store::default());
    let recorder = ActivityRecorder::new(ActivityService::new(store.clone()));
    let admission = ingress::Admission::new(&recorder, None);
    let reading = Arc::new(Semaphore::new(1));
    let reader = reading.clone();
    let app = Router::new()
        .route(
            "/api/v1/agents/{id}",
            get(move || async move {
                let _held = reader.acquire().await.unwrap();
                std::future::pending::<StatusCode>().await
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            recorder,
            crate::activity::record,
        ))
        .layer(axum::middleware::from_fn(
            |req: Request, next: axum::middleware::Next| async move {
                request_audit::bind(VerifiedActor {
                    subject: SubjectId::new("reader"),
                    channel: ActivityChannel::Web,
                    credential: Credential::WebSession,
                    scope: "personal",
                })
                .await
                .unwrap();
                next.run(req).await
            },
        ))
        .layer(axum::middleware::from_fn_with_state(
            admission,
            ingress::audit,
        ));
    dependency.checked(Instant::now(), true);
    let generation = Generation::new(app, None, None, Some(dependency));
    assert!(gate.publish(generation.clone()));
    let started = Instant::now();
    let response = request(&gate.router(), "/api/v1/agents/agt_fixture").await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(Instant::now() - started, inventory::HEADER_BUDGET);
    tokio::task::yield_now().await;
    assert_eq!(reading.available_permits(), 1);
    assert_eq!(gate.bounded.available_permits(), BOUNDED_REQUESTS);
    gate.withdraw();
    generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
    let rows = store.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].actor, Some(SubjectId::new("reader")));
    assert_eq!(rows[0].outcome, ActivityOutcome::Failed("503".into()));
    assert_eq!(rows[0].detail.get(DetailKey::HttpStatus), Some("503"));
}

#[tokio::test(start_paused = true)]
async fn first_header_deadline_retains_work_and_a_response_body_retains_its_generation() {
    let gate = Gate::new();
    let app = gate.router();
    let dep = super::super::Dependency::default();
    dep.checked(Instant::now(), true);
    let complete = Arc::new(Notify::new());
    let work = complete.clone();
    let generation = Generation::new(
        Router::new()
            .route(
                "/api/v1/agents",
                post(move |headers: HeaderMap| async move {
                    assert_eq!(headers["idempotency-key"], "original-create-key");
                    work.notified().await;
                    "finished"
                }),
            )
            .route("/stream", get(|| async { "body" })),
        None,
        None,
        Some(dep),
    );
    assert!(gate.publish(generation.clone()));
    let stream = request(&app, "/stream").await;
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/agents")
                .header("idempotency-key", "original-create-key")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    gate.withdraw();
    assert!(generation.join(Instant::now()).await.is_err());
    complete.notify_one();
    tokio::task::yield_now().await;
    assert!(generation.join(Instant::now()).await.is_err());
    drop(stream);
    generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn sse_stream_closes_on_drain_while_non_sse_body_is_preserved() {
    use axum::http::header::CONTENT_TYPE;
    use http_body_util::BodyExt as _;

    let gate = Gate::new();
    let app = gate.router();
    let generation = Generation::new(
        Router::new().route(
            "/sse",
            get(|| async {
                let pending = futures_util::stream::pending::<Result<Bytes, std::io::Error>>();
                Response::builder()
                    .header(CONTENT_TYPE, "text/event-stream")
                    .body(Body::from_stream(pending))
                    .unwrap()
            }),
        ),
        None,
        None,
        None,
    );
    assert!(gate.publish(generation.clone()));
    let response = request(&app, "/sse").await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    gate.close();
    assert!(body.frame().await.is_none());
    drop(body);
    generation
        .join(Instant::now() + Duration::from_millis(10))
        .await
        .unwrap();
}
