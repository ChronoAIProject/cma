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
