use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[tokio::test]
async fn protocol_extraction_keeps_both_served_openapi_documents_byte_identical() {
    let router = layer1_public::rest::router();
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            648_816,
            "debff12712c1a5ede00f55e87c34bf9c8bfea1a7006b643eee53dd3ee54c8591",
        ),
        (
            "/agent-manager/openapi.json",
            252_075,
            "4ecdc6a7cf9344a0cd884eaa2a101bfd0abd109cfcd4005eb1f49b4182096119",
        ),
    ] {
        let response = router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body = to_bytes(response.into_body(), 16 * 1024 * 1024)
            .await
            .unwrap();
        let actual_sha256 = format!("{:x}", Sha256::digest(&body));
        assert_eq!(
            (body.len(), actual_sha256.as_str()),
            (baseline_size, baseline_sha256),
            "{path}"
        );
    }
}
