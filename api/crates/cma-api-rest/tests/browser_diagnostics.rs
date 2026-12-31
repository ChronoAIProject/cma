use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use cma_api_rest::rest::telemetry::browser::router;
use tower::ServiceExt;

#[tokio::test]
async fn browser_diagnostics_preserve_rate_limit_before_body_read() {
    let app = router();
    let mut limited = false;
    let mut read_body = false;
    for _ in 0..128 {
        let response = app
            .clone()
            .oneshot(
                Request::post("/api/v1/telemetry/browser")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("invalid JSON"))
                    .unwrap(),
            )
            .await
            .unwrap();
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            assert_eq!(response.headers()[header::RETRY_AFTER], "1");
            limited = true;
            break;
        }
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        read_body = true;
    }
    assert!(read_body);
    assert!(limited);
}
