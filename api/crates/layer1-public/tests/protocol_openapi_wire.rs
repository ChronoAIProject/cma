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
            648_209,
            "f98c78e87e863fc8e9e99e3657a3a37190b01ff864e13ed8dc1f4ebc2e03ef5f",
        ),
        (
            "/agent-manager/openapi.json",
            251_939,
            "40202fa0b62ab139df9b1c70ab1302c05ce5d0f1657bac50fa494e8c7a4da3fb",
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
