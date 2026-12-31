use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[tokio::test]
async fn protocol_extraction_keeps_both_served_openapi_documents_byte_identical() {
    let router = layer1_public::rest::router();
    // Include the approval refusal responses and updated access-approval summary.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            648_930,
            "369dabe5dff979ca745ecd2af2d20f54faa8d698b1a7ea3cdf2734a370f77e9e",
        ),
        (
            "/agent-manager/openapi.json",
            252_189,
            "0e6eb324bd17bbc8ea9462ad2351e7e1f27da5d1427b3adfb809f08739f9efe5",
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
