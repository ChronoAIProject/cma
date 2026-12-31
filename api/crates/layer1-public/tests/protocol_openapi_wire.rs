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
    // guide to owner links, the complete service list of an approval, and the
    // optional Sandbox credential renewal notice in the detail and event schemas.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            652_375,
            "b6d7f2679ad5c84edbb28496a300de11ed5d2590ab043b975323af850fe45c9a",
        ),
        (
            "/agent-manager/openapi.json",
            255_061,
            "ed92d40ffb23bfb4116e3596235c3b8d4e5e4282b11282814a996ae59002ea69",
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
