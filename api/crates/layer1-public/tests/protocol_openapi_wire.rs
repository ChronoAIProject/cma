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
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            651_472,
            "324ba23767a9544783c8ed465a6059d3ba6846a07ac4f93d58af871b31d8a9b0",
        ),
        (
            "/agent-manager/openapi.json",
            254_158,
            "1472b500b14468bc07af87f3350f0c89c1377736aceb92c831cdab1aebb18bb6",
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
