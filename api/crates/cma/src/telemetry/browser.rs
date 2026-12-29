pub(crate) use layer1_public::rest::browser_fault_reporting::{initialize, router};

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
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
