use super::*;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    routing::get,
    Router,
};
use tower::ServiceExt;

fn recorder() -> metrics_exporter_prometheus::PrometheusRecorder {
    metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder()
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

#[test]
fn diagnostic_configuration_defaults_off_independently_of_buffered_reads() {
    use crate::config::FeatureFlags;
    for value in [None, Some("false"), Some("true")] {
        let flags = FeatureFlags::from_lookup(&mut |key| {
            Ok(if key == "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED" {
                value.map(str::to_owned)
            } else {
                None
            })
        })
        .unwrap();
        assert_eq!(flags.context_diagnostics, value == Some("true"));
        assert!(!flags.retained_context_lookup);
    }
    let flags = FeatureFlags::from_lookup(&mut |key| {
        Ok((key == "CHRONO_CMAEG_RETAINED_CONTEXT_LOOKUP_ENABLED").then(|| "true".into()))
    })
    .unwrap();
    assert!(flags.retained_context_lookup);
    assert!(!flags.context_diagnostics);
    for invalid in ["", "TRUE", "1", "private-invalid-option"] {
        let error = FeatureFlags::from_lookup(&mut |key| {
            Ok((key == "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED").then(|| invalid.into()))
        })
        .unwrap_err();
        assert_eq!(
            error,
            "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED must be true or false"
        );
    }
}
