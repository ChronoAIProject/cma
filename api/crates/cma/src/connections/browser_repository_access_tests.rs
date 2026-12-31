use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::Response,
    Extension, Router,
};
use cma_connections::BrowserConnections;
use layer1_public::AuthenticatedSubject;
use layer2_core::{Authorization, Caller, SubjectId};
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::browser_test_support::{repository_fixture, target};
use crate::auth::{AuthMode, AuthState};

fn router(state: Arc<BrowserConnections>, auth: Arc<AuthState>, caller: &Caller) -> Router {
    super::router(state, auth)
        .layer(Extension(AuthenticatedSubject(caller.subject.clone())))
        .layer(Extension(caller.authorization.clone()))
}

async fn report(app: &Router, body: &Value) -> Response {
    app.clone()
        .oneshot(
            Request::post("/auth/connections/repository-access")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn problem(app: &Router, request: &Value) -> (StatusCode, Value) {
    let response = report(app, request).await;
    let status = response.status();
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let problem: Value = serde_json::from_slice(&body).unwrap();
    (status, problem["type"].clone())
}

#[tokio::test]
async fn repository_scope_check_is_opt_in_and_requires_the_callers_target() {
    let caller = Caller::new(SubjectId::new("owner"), Authorization::none());
    let auth = AuthState::in_memory(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Trusted {
            subject: caller.subject.to_string(),
        },
        None,
    );
    let broker = Arc::new(
        crate::trigger::CmaServiceConnectionBroker::from_auth_config(
            auth.fixture_mode(),
            None,
            auth.clone(),
        )
        .unwrap(),
    );
    let legacy = json!({"target": target()});
    let requested = json!({"target": target(), "github_operation":"public_repository_write"});
    let recovery_only = router(
        repository_fixture(broker.clone(), false),
        auth.clone(),
        &caller,
    );
    assert_eq!(
        report(&recovery_only, &legacy).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        problem(&recovery_only, &requested).await,
        (
            StatusCode::NOT_FOUND,
            json!("https://spec.chrono-ai.fun/cma/1.0/problems/connection_target_not_found"),
        ),
    );
    let state = repository_fixture(broker, true);
    let app = router(state.clone(), auth.clone(), &caller);
    for (body, expected) in [
        (legacy, json!({"owner":"owner"})),
        (
            requested.clone(),
            json!({
                "owner":"owner",
                "github_scope_check": {
                    "operation":"public_repository_write", "status":"verification_unavailable"
                }
            }),
        ),
    ] {
        let response = report(&app, &body).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let mut report: Value = serde_json::from_slice(&bytes).unwrap();
        let facts = report.as_object_mut().unwrap().remove("ux_v1").unwrap();
        assert_eq!(report, expected);
        assert_eq!(facts["target"], serde_json::to_value(target()).unwrap());
        assert_eq!(
            facts["inventory"],
            json!({"status":"unavailable","connections":[]})
        );
        assert_eq!(facts["binding"], json!({"state":"unknown"}));
        assert_eq!(
            facts["actions"],
            json!({
                "can_preview":false,
                "can_approve_exact_connection":false,
                "can_replace_retained_task_connection":false
            })
        );
        assert!(facts.get("assessment").is_none());
    }
    let selection_without_operation = json!({"target":target(), "github_connection_id":"selected"});
    assert_eq!(
        problem(&app, &selection_without_operation).await,
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!("https://spec.chrono-ai.fun/cma/1.0/problems/invalid_connection_request"),
        ),
    );
    let stranger = Caller::new(SubjectId::new("stranger"), Authorization::none());
    let foreign = router(state, auth, &stranger);
    assert_eq!(
        problem(&foreign, &requested).await,
        (
            StatusCode::NOT_FOUND,
            json!("https://spec.chrono-ai.fun/cma/1.0/problems/connection_target_not_found"),
        ),
    );
}

#[tokio::test]
async fn repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection() {
    use crate::trigger::GithubRepositoryFixture;
    let fixture_provider = GithubRepositoryFixture::start().await;
    fixture_provider.set_default_private_read(false);
    let owner = Caller::new(SubjectId::new("owner"), Authorization::none());
    let auth = AuthState::in_memory(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Trusted {
            subject: owner.subject.to_string(),
        },
        None,
    );
    let state = repository_fixture(fixture_provider.broker(), true);
    let app = router(state.clone(), auth.clone(), &owner);
    let body = json!({
        "target": target(),
        "github_operation": "private_repository_read",
        "github_connection_id": "selected"
    });
    let foreign = Caller::new(SubjectId::new("stranger"), Authorization::none());
    let foreign = router(state, auth, &foreign);
    assert_eq!(
        problem(&foreign, &body).await,
        (
            StatusCode::NOT_FOUND,
            json!("https://spec.chrono-ai.fun/cma/1.0/problems/connection_target_not_found"),
        ),
    );
    assert_eq!(fixture_provider.provider_reads(), 0);

    let response = report(&app, &body).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    let facts = &report["ux_v1"];
    assert_eq!(report["github_scope_check"]["status"], "insufficient_scope");
    assert_eq!(facts["inventory"]["status"], "complete");
    assert_eq!(facts["inventory"]["connections"][0]["id"], "selected");
    assert_eq!(facts["binding"], json!({"state":"unknown"}));
    assert_eq!(facts["assessment"]["connection_id"], "selected");
    assert_eq!(facts["assessment"]["scope_status"], "insufficient");
    assert_eq!(
        facts["assessment"]["missing_capabilities"],
        json!(["private_repository_read"])
    );
    assert_eq!(facts["assessment"]["repository_status"], "not_checked");
    assert_eq!(facts["assessment"]["reference_status"], "not_checked");
    assert_eq!(facts["actions"]["can_preview"], true);
    assert_eq!(facts["actions"]["can_approve_exact_connection"], false);
}
