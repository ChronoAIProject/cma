use axum::{
    body::{to_bytes, Body, Bytes},
    extract::Request,
    routing::get,
    Router,
};
use cma_conversation_service::file_identity::{self, PreviewIntake};
use std::{convert::Infallible, time::Duration};
use tower::ServiceExt;

#[test]
fn encodes_the_original_json_as_sensitive_unpadded_base64() {
    let header = file_identity::encode(&"hello").unwrap();
    assert_eq!(header.as_bytes(), b"ImhlbGxvIg");
    assert!(header.is_sensitive());
    assert_eq!(
        file_identity::decode::<String>(&header).as_deref(),
        Some("hello")
    );
    for malformed in ["?", "eA", "ImhlbGxvIg="] {
        let header = malformed.parse().unwrap();
        assert_eq!(file_identity::decode::<String>(&header), None);
    }
    let at_limit = file_identity::encode(&"a".repeat(2302)).unwrap();
    assert_eq!(at_limit.len(), 3072);
    assert!(file_identity::encode(&"a".repeat(2303)).is_err());
}

#[tokio::test]
async fn the_serving_route_and_actual_header_instances_are_used() {
    const PROOF: &str = "x-test-peer-proof";
    let router = Router::new().route(
        "/api/v1/agents/{id}/files/content",
        get(|request: Request| async move {
            let projected = file_identity::projected_proof(&request, true, 0, Some("original"));
            match (file_identity::intake(&request, PROOF), projected) {
                (PreviewIntake::Read, Some("original")) => "read",
                (PreviewIntake::Strip, _) => "strip",
                (PreviewIntake::Refuse, _) => "refuse",
                _ => "unexpected",
            }
        }),
    );
    let at_limit = "a".repeat(3072);
    let oversized = "a".repeat(3073);
    for (proof, headers, expected) in [
        (true, vec![at_limit.as_str()], "read"),
        (true, vec![oversized.as_str()], "refuse"),
        (false, vec!["one"], "strip"),
        (true, vec!["one", "two"], "refuse"),
    ] {
        let mut builder =
            Request::builder().uri("/api/v1/agents/example/files/content?mode=preview");
        if proof {
            builder = builder.header(PROOF, "present");
        }
        for value in headers {
            builder = builder.header(file_identity::HEADER, value);
        }
        let response = router
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn rejects_a_nonempty_body_and_waits_only_the_original_budget() {
    assert_eq!(file_identity::read_empty(Body::empty()).await, Ok(()));
    assert_eq!(file_identity::read_empty(Body::from("x")).await, Err(()));
    let pending = futures_util::stream::pending::<Result<Bytes, Infallible>>();
    let before = tokio::time::Instant::now();
    assert_eq!(
        file_identity::read_empty(Body::from_stream(pending)).await,
        Err(())
    );
    assert_eq!(before.elapsed(), Duration::from_secs(2));
}
