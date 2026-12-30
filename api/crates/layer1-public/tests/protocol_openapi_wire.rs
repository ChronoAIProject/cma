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
    // guide to owner links, the complete service list of an approval, and
    // the optional retained choice warning.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            651_917,
            "d3518e622407c3ade73e9d9f73992249f7567559233baaa25fbf0297008302a6",
        ),
        (
            "/agent-manager/openapi.json",
            254_603,
            "60858f326869c6f958de40874f47dae420fc7ccc54a62e01ec88ccd2aa712b05",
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
