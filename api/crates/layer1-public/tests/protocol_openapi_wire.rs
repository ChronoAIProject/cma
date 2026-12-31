use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[tokio::test]
async fn protocol_extraction_keeps_both_served_openapi_documents_byte_identical() {
    let router = layer1_public::rest::router();
    // Include the approval refusal responses, the updated access-approval
    // summary, the refusals of calls that also accept a personal agent key, the
    // guide to owner links and the complete service list of an approval.
    // The full document also includes the Notifications routes.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            665_322,
            "1279dc82745d8db6e9801637267a70ea075f20d4a266ac70cdc92a9c2a9beadd",
        ),
        (
            "/agent-manager/openapi.json",
            254_336,
            "1a170fc4214fadb5a8c710776a0eab2616f084e3ec7cfd1ff8a558b75c1e2aa0",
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
