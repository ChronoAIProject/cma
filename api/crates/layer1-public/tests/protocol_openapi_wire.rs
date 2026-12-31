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
    // Include the optional warning for a retained Agent settings choice.
    // Both documents describe Agent name limits and existing 422 responses.
    // The full document also includes the Notifications routes.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            667_061,
            "f96c5206832726f31e8969e144552145b3f8ad5c663f659479a6932c512aab43",
        ),
        (
            "/agent-manager/openapi.json",
            255_774,
            "d1352f36388db74a4b174daeeede49bc2fa83bc637ad0fd98ad7d8c2e8e78e98",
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
