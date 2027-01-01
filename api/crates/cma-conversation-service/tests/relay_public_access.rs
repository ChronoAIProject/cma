use axum::{
    body::{to_bytes, Body},
    http::{header, Method, StatusCode, Uri},
    response::Response,
};
use cma_conversation_service::{
    relay_public_access::{operation, refusal, PublicRefusal},
    relay_public_access_policy::RelayPublicOperation,
};
use cma_types::resource_access::ResourceCapability;
use std::cell::Cell;

#[test]
fn parses_the_original_route_and_decodes_only_the_browser_control_query() {
    let parse = |target: &'static str| operation(&Method::GET, &Uri::from_static(target));

    assert_eq!(parse("/api/v1/agents/example"), Err(StatusCode::FORBIDDEN));
    assert_eq!(
        parse("/api/v1/agents/example/files/extra"),
        Err(StatusCode::METHOD_NOT_ALLOWED)
    );
    assert_eq!(
        parse("/api/v1/agents/example/browser/control?operation%5Fid="),
        Ok(RelayPublicOperation::Files(
            ResourceCapability::ManageSharing,
            false
        ))
    );
    for uri in [
        "/api/v1/agents/example/browser/control?other=first&operation%5Fid=&trailing=last",
        "/api/v1/agents/example/browser/control?operation_id=first&other=last",
    ] {
        assert_eq!(
            parse(uri),
            Ok(RelayPublicOperation::Files(ResourceCapability::ManageSharing, false)),
        );
    }
    assert_eq!(
        parse("/api/v1/agents/example/browser/control?other=operation_id"),
        Ok(RelayPublicOperation::Files(
            ResourceCapability::ViewHistory,
            false
        ))
    );
    assert_eq!(
        parse("/api/v1/agents/example/files/content?operation_id=elsewhere"),
        Ok(RelayPublicOperation::Files(
            ResourceCapability::ViewFiles,
            false
        ))
    );
}

#[tokio::test]
async fn retains_the_problem_response_and_the_distinct_deletion_writer() {
    let observed = Cell::new(false);
    let response = refusal(PublicRefusal::Status(StatusCode::UNAUTHORIZED), || {
        observed.set(true);
        Response::new(Body::empty())
    });
    assert!(!observed.get());
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({
            "type": "about:blank",
            "title": "Agent access unavailable",
            "status": 401,
            "code": "authentication_required",
            "detail": "Current authority does not permit routing this Agent operation.",
        })
    );

    let response = refusal(PublicRefusal::AccountDeletionInProgress, || {
        observed.set(true);
        let mut response = Response::new(Body::from("original deletion response"));
        *response.status_mut() = StatusCode::CONFLICT;
        response
    });
    assert!(observed.get());
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap(),
        "original deletion response"
    );
}
