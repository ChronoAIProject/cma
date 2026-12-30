use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

#[tokio::test]
async fn protocol_extraction_keeps_both_served_openapi_documents_byte_identical() {
    let router = layer1_public::rest::router();
    // The served settings schema includes the optional retained choice warning.
    for (path, baseline_size, baseline_sha256) in [
        (
            "/openapi.json",
            649_774,
            "5c02436054b71927f48c06c64023aef99c13f6b5193fc60bfeec77f1709f7599",
        ),
        (
            "/agent-manager/openapi.json",
            252_456,
            "afed9cc3ff9db889cb19036abc7078e00d03dc948a074e75da2aa1b1fd0b57de",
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
