use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[tokio::test]
async fn protocol_extraction_keeps_both_served_openapi_documents_byte_identical() {
    let router = layer1_public::rest::router();
    // Include the optional Sandbox credential renewal notice in the detail
    // and event schemas served by both routes.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            650_232,
            "1b05cef1fcad519981d124bd457d04a6e8bdd5358549b94b568f4b95cb564e08",
        ),
        (
            "/agent-manager/openapi.json",
            252_914,
            "c7c316dbfb50506dc62335210386f1ff1d7031a9c73b9372d59d26b52d95879c",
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
