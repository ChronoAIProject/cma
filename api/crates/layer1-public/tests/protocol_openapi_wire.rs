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
    // Both documents describe personal access refusals and optional lifecycle guidance.
    // The full document also includes Notifications, the signed access request
    // and the default Sandbox service list in the account quota.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            673_013,
            "83034ddf89d8a449e3df6304fb1b227c129c098875e614ef5a2b16e7722e2f22",
        ),
        (
            "/agent-manager/openapi.json",
            258_148,
            "91a28a83026362c88c997a0b727e186774ca31e13fa1ffea02d98ab623df6b19",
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
