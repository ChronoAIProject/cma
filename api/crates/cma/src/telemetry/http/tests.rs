use super::*;
use axum::{
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use futures_util::stream;
use tower::ServiceExt;

fn recorder() -> metrics_exporter_prometheus::PrometheusRecorder {
    metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder()
}

#[tokio::test]
async fn attempts_use_route_templates_and_count_bytes_without_claiming_terminals() {
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route("/agents/{id}", get(|| async { "hello" }))
        .layer(axum::middleware::from_fn(observe));
    for id in ["private-agent-one", "private-agent-two"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/agents/{id}?token=private-query"))
                    .header("x-request-id", "private-correlation")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            "hello"
        );
    }
    let text = handle.render();
    assert!(text.contains("cma_http_attempts_total{route=\"/agents/{id}\",method=\"GET\"} 2"));
    assert!(text
        .contains("cma_http_response_body_bytes_total{route=\"/agents/{id}\",method=\"GET\"} 10"));
    assert!(text.contains("reason=\"eof\"} 2"));
    for private in [
        "private-agent",
        "private-query",
        "private-correlation",
        "terminal",
    ] {
        assert!(
            !text.contains(private),
            "metrics leaked or misclassified: {private}"
        );
    }
}

#[tokio::test]
async fn sse_body_drop_and_body_error_are_observation_outcomes_after_http_200() {
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route(
            "/sse",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>()),
                )
            }),
        )
        .route(
            "/error",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream::once(async {
                        Err::<Bytes, _>(std::io::Error::other("private upstream detail"))
                    })),
                )
            }),
        )
        .layer(axum::middleware::from_fn(observe))
        .layer(axum::middleware::from_fn(count_errors));
    let response = app
        .clone()
        .oneshot(Request::builder().uri("/sse").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/error")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(axum::body::to_bytes(response.into_body(), 1024)
        .await
        .is_err());
    let text = handle.render();
    assert!(text.contains("cma_sse_observation_closed_total{route=\"/sse\",reason=\"dropped\"} 1"));
    assert!(text.contains("cma_sse_observation_closed_total{route=\"/error\",reason=\"error\"} 1"));
    assert!(!text.contains("cma_errors_total"));
    assert!(!text.contains("private upstream"));
    assert!(!text.contains("terminal"));
}

#[tokio::test]
async fn final_http_errors_export_only_bounded_codes() {
    use layer1_public::{responses::v2, rest::HttpProblem};

    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route(
            "/limited",
            get(|| async {
                HttpProblem::RateLimited {
                    retry_after_seconds: 5,
                }
            }),
        )
        .route("/responses", get(|| async { v2::resource_not_found() }))
        .route(
            "/raw",
            get(|| async {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(serde_json::json!({"code": "synthetic_dynamic_code"})),
                )
                    .into_response()
            }),
        )
        .route("/ok", get(|| async { StatusCode::OK }))
        .layer(axum::middleware::from_fn(count_errors));
    for (path, status) in [
        ("/limited", 429),
        ("/limited", 429),
        ("/responses", 404),
        ("/raw", 503),
        ("/ok", 200),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), status);
    }
    let text = handle.render();
    let samples: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("cma_errors_total{"))
        .collect();
    assert_eq!(samples.len(), 3, "{text}");
    for (code, count) in [
        ("rate_limited", 2),
        ("response_not_found", 1),
        ("unclassified", 1),
    ] {
        let expected = format!(
            "cma_errors_total{{component=\"am\",error_code=\"{code}\",boundary=\"http\"}} {count}"
        );
        assert!(samples.contains(&expected.as_str()), "{text}");
    }
}

#[tokio::test]
async fn frame_wrapper_preserves_trailers() {
    let recorder = recorder();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let mut trailers = axum::http::HeaderMap::new();
    trailers.insert("x-trailer", "kept".parse().unwrap());
    let frames = stream::iter([
        Ok::<_, std::io::Error>(Frame::data(Bytes::from_static(b"one"))),
        Ok(Frame::trailers(trailers.clone())),
    ]);
    let mut observed = ObservedBody {
        body: Body::new(http_body_util::StreamBody::new(frames)),
        bytes: metrics::counter!("cma_http_response_body_bytes_total", "route" => "/frames", "method" => "GET"),
        route: "/frames".into(),
        method: "GET",
        sse: false,
        contract_observed: false,
        contract: None,
        consumer: "unknown",
        protocol: "other",
        started: Instant::now(),
        finished: false,
    };
    let frame = std::future::poll_fn(|cx| Pin::new(&mut observed).poll_frame(cx))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(frame.into_data().unwrap(), Bytes::from_static(b"one"));
    let frame = std::future::poll_fn(|cx| Pin::new(&mut observed).poll_frame(cx))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(frame.into_trailers().unwrap(), trailers);
    assert!(
        std::future::poll_fn(|cx| Pin::new(&mut observed).poll_frame(cx))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn dropping_request_before_headers_keeps_attempt_and_cancellation_counts() {
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    {
        let app = Router::new()
            .route("/cancel", get(std::future::pending::<()>))
            .layer(axum::middleware::from_fn(observe));
        let mut request = Box::pin(
            app.oneshot(
                Request::builder()
                    .uri("/cancel")
                    .body(Body::empty())
                    .unwrap(),
            ),
        );
        assert!(futures_util::poll!(&mut request).is_pending());
    }
    let text = handle.render();
    assert!(text
        .contains("cma_http_before_headers_cancelled_total{route=\"/cancel\",method=\"GET\"} 1"));
    assert!(text.contains("cma_http_in_flight{route=\"/cancel\",method=\"GET\"} 0"));
}

#[tokio::test(start_paused = true)]
async fn long_quiet_sse_is_not_closed_or_classified_as_a_terminal_by_elapsed_time() {
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route(
            "/long",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>()),
                )
            }),
        )
        .layer(axum::middleware::from_fn(observe));
    let response = app
        .oneshot(Request::builder().uri("/long").body(Body::empty()).unwrap())
        .await
        .unwrap();
    tokio::time::advance(std::time::Duration::from_secs(601)).await;
    assert!(!handle.render().contains("cma_sse_observation_closed_total"));
    drop(response);
    assert!(handle
        .render()
        .contains("cma_sse_observation_closed_total{route=\"/long\",reason=\"dropped\"} 1"));
}

#[tokio::test]
async fn trusted_auth_attribution_reaches_outer_metrics_and_forged_headers_do_not() {
    use crate::telemetry::request::{Consumer, Resolution};
    async fn verified(request: axum::extract::Request, next: Next) -> Response {
        let mut resolution = Resolution::start(&request, "ambient");
        resolution.finish("resolved", Consumer::Nyxid);
        drop(resolution);
        next.run(request).await
    }
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route(
            "/api/v2/responses/{id}",
            get(|| async { ([(header::CONTENT_TYPE, "text/event-stream")], Body::empty()) })
                .layer(axum::middleware::from_fn(verified)),
        )
        .route(
            "/api/v1/defaults",
            get(|| async { StatusCode::UNAUTHORIZED }),
        )
        .layer(axum::middleware::from_fn(observe));
    for uri in ["/api/v2/responses/private-id", "/api/v1/defaults"] {
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("x-consumer", "internal")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    }
    let text = handle.render();
    assert!(text.contains("route=\"/api/v2/responses/{id}\",method=\"GET\",status=\"200\",consumer=\"nyxid\",protocol=\"responses\""));
    assert!(text.contains("route=\"/api/v1/defaults\",method=\"GET\",status=\"401\",consumer=\"unknown\",protocol=\"rest\""));
    assert!(text.contains("cma_sse_contract_opened_total{stream_kind=\"unclassified_stream\",consumer=\"nyxid\",protocol=\"responses\"} 1"));
    assert!(text.contains("cma_sse_contract_closed_total{stream_kind=\"unclassified_stream\",consumer=\"nyxid\",protocol=\"responses\",reason=\"unclassified_stream\"} 1"));
    assert!(!text.contains("consumer=\"internal\""));
    assert!(!text.contains("private-id"));
}

#[tokio::test]
async fn established_sse_has_one_contract_open_and_close() {
    use axum::response::{sse::Event, Sse};
    let recorder = recorder();
    let handle = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let app = Router::new()
        .route(
            "/api/v1/responses",
            get(|| async {
                Sse::new(stream::iter([Ok::<_, std::convert::Infallible>(
                    Event::default().event("response.completed").data("{}"),
                )]))
            }),
        )
        .layer(axum::middleware::from_fn(observe));
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/responses")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .contains("response.completed"));
    let text = handle.render();
    assert!(
        text.contains("cma_sse_contract_opened_total{stream_kind=\"unclassified_stream\",consumer=\"unknown\",protocol=\"responses\"} 1"),
        "missing established SSE denominator: {text}"
    );
    assert!(
        text.contains("cma_sse_contract_closed_total{stream_kind=\"unclassified_stream\",consumer=\"unknown\",protocol=\"responses\",reason=\"unclassified_stream\"} 1"),
        "missing semantic close: {text}"
    );
}

#[path = "contract_tests.rs"]
mod contract_tests;
