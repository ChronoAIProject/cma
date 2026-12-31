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
    // The full document also includes the Notifications routes.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            666_314,
            "6574a1f2d5dd4989f55198916e515e6af506829fb4314b5c51c15253963f7c34",
        ),
        (
            "/agent-manager/openapi.json",
            255_328,
            "e721fc7ad53ea0ba0e56c79e5de131eeba70f5fa64c98139717e7d5d5be32997",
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
