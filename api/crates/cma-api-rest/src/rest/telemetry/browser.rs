//! A bounded, anonymous diagnostic receiver, independent of auth and Mongo.
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use governor::{Quota, RateLimiter};
use std::{num::NonZeroU32, sync::Arc};

use crate::{
    browser_diagnostics_rules::{browser_admission, BrowserAdmission},
    rest::{browser_telemetry_router, BrowserFault},
};

type Budget = governor::DefaultDirectRateLimiter;

// formal: no decision — Initialize the fixed browser diagnostic counter labels to zero.
pub fn initialize() {
    for kind in [
        "uncaught_error",
        "unhandled_rejection",
        "react_error",
        "resource_error",
        "chunk_error",
    ] {
        metrics::counter!("cma_browser_fault_reports_total", "kind" => kind).absolute(0);
    }
    metrics::counter!("cma_browser_fault_reports_limited_total").absolute(0);
}

// formal: no decision — Attach the fixed quota, counters and middleware to the browser router.
pub fn router() -> Router {
    let budget = Arc::new(RateLimiter::direct(Quota::per_second(
        NonZeroU32::new(20).unwrap(),
    )));
    browser_telemetry_router(|fault: BrowserFault| {
        metrics::counter!("cma_browser_fault_reports_total", "kind" => fault.as_str()).increment(1);
    })
    .layer(middleware::from_fn_with_state(budget, limit))
}

// formal: core — Observe the rate check once and preserve the limited response before reading the request. | browser_diagnostics_rules::browser_admission
async fn limit(State(budget): State<Arc<Budget>>, request: Request, next: Next) -> Response {
    match browser_admission(budget.check()) {
        BrowserAdmission::Accept => next.run(request).await,
        BrowserAdmission::Limited(retry_after) => {
            metrics::counter!("cma_browser_fault_reports_limited_total").increment(1);
            (StatusCode::TOO_MANY_REQUESTS, [("retry-after", retry_after)]).into_response()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;
    #[tokio::test]
    async fn limits_reports_before_reading_the_body() {
        let app = router();
        let mut limited = false;
        for _ in 0..30 {
            let response = app
                .clone()
                .oneshot(
                    axum::http::Request::post("/api/v1/telemetry/browser")
                        .header("content-type", "application/json")
                        .body(axum::body::Body::from(r#"{"kind":"chunk_error"}"#))
                        .unwrap(),
                )
                .await
                .unwrap();
            limited |= response.status() == StatusCode::TOO_MANY_REQUESTS;
        }
        assert!(limited);
    }
}
