//! Compose the final public listener router and its response boundary.
use axum::{
    middleware::{from_fn, from_fn_with_state},
    Router,
};
use std::sync::Arc;
use tower_http::{catch_panic::CatchPanicLayer, limit::RequestBodyLimitLayer};

pub(super) fn mount(
    router: Router,
    browser: Option<cma_service_auth::NyxIdAuth>,
    console: Option<Router>,
    request_audit: Option<Arc<crate::request_audit::Writer>>,
) -> Router {
    let mut router = router
        .layer(RequestBodyLimitLayer::new(crate::REQUEST_BODY_LIMIT_BYTES))
        .layer(CatchPanicLayer::custom(
            crate::http::problems::panic_response,
        ));
    if let Some(browser) = browser {
        router = router.merge(cma_service_auth::session::router(browser));
    }
    // The console keeps its own OAuth session, CSRF and owner checks.
    let router = router.merge(console.unwrap_or_default());
    let router = match request_audit {
        Some(writer) => router.layer(from_fn_with_state(writer, crate::request_audit::audit)),
        None => router,
    };
    // Observe the final response once, outside nested route instrumentation.
    router.layer(from_fn(crate::telemetry::http::count_errors))
}

pub(super) fn ingress_callbacks(
    ingress: crate::ingress::IngressState,
    waiters: Arc<crate::delivery::sync::SyncRegistry>,
) -> Router {
    use crate::http;
    http::events::router(http::events::CustomIngressState {
        ingress: ingress.clone(),
        waiters,
    })
    .merge(http::native_lark::router(ingress.clone()))
    .merge(http::whatsapp::router(ingress.clone()))
    .merge(http::telegram::router(ingress.clone()))
    .merge(http::callbacks::router(ingress))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{header::CONTENT_LENGTH, Request, StatusCode},
        routing::{get, post},
    };
    use cmaeg_core::problem::ProblemCode;
    use tower::ServiceExt;

    async fn panic_handler() -> StatusCode {
        panic!("synthetic panic");
    }

    #[tokio::test]
    async fn final_http_errors_are_counted_once_after_protocol_mapping() {
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _recording = metrics::set_default_local_recorder(&recorder);
        let typed = crate::telemetry::http::instrument(Router::new().route(
            "/typed",
            get(|| async {
                crate::http::problems::problem(
                    StatusCode::SERVICE_UNAVAILABLE,
                    ProblemCode::ProviderUnavailable,
                    "synthetic_detail",
                )
            }),
        ));
        let router = crate::telemetry::http::instrument(
            typed
                .route("/mapped", get(|| async { StatusCode::BAD_REQUEST }))
                .route("/accepted", get(|| async { StatusCode::ACCEPTED }))
                .layer(from_fn(crate::http::problems::protocol_headers)),
        )
        .route("/raw", get(|| async { StatusCode::BAD_GATEWAY }))
        .route("/panic", get(panic_handler))
        .route("/limited", post(|| async { StatusCode::OK }));
        let app = mount(router, None, None, None);
        for (path, status) in [
            ("/typed", 503),
            ("/mapped", 400),
            ("/raw", 502),
            ("/panic", 500),
            ("/accepted", 202),
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), status);
        }
        let response = app
            .oneshot(
                Request::post("/limited")
                    .header(CONTENT_LENGTH, crate::REQUEST_BODY_LIMIT_BYTES + 1)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let text = handle.render();
        let samples: Vec<_> = text
            .lines()
            .filter(|line| line.starts_with("cma_errors_total{"))
            .collect();
        assert_eq!(samples.len(), 4, "{text}");
        for (code, count) in [
            ("provider_unavailable", 1),
            ("invalid_request", 1),
            ("internal", 1),
            ("unclassified", 2),
        ] {
            let expected = format!(
                "cma_errors_total{{component=\"eg\",error_code=\"{code}\",boundary=\"http\"}} {count}"
            );
            assert!(samples.contains(&expected.as_str()), "{text}");
        }
    }
}
