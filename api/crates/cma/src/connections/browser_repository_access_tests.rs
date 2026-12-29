use std::sync::Arc;

use axum::{extract::State, http::header, Json};
use cma_connections::{
    test_support::{report, repository_fixture, repository_target as target},
    ConnectionError,
};
use layer1_public::AuthenticatedCaller;
use layer2_core::{Authorization, Caller, SubjectId};

use crate::auth::AuthState;

#[tokio::test]
async fn repository_scope_check_is_opt_in_and_requires_the_callers_target() {
    use crate::auth::AuthMode;
    use serde_json::{json, Value};

    let (mut connections, caller) = repository_fixture();
    let auth = AuthState::in_memory(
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
    connections.configure_repository_for_test(broker.clone(), false);
    let legacy = json!({"target": target()});
    let requested = json!({"target": target(), "github_operation":"public_repository_write"});
    let recovery_only = Arc::new(connections);
    assert!(report(
        State(recovery_only.clone()),
        AuthenticatedCaller(caller.clone()),
        Json(serde_json::from_value(legacy.clone()).unwrap()),
    )
    .await
    .is_ok());
    assert!(matches!(
        report(
            State(recovery_only.clone()),
            AuthenticatedCaller(caller.clone()),
            Json(serde_json::from_value(requested.clone()).unwrap()),
        )
        .await,
        Err(ConnectionError::NotFound)
    ));
    let mut connections = Arc::into_inner(recovery_only).expect("the test owns the state");
    connections.configure_repository_for_test(broker, true);
    let state = Arc::new(connections);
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
        let response = report(
            State(state.clone()),
            AuthenticatedCaller(caller.clone()),
            Json(serde_json::from_value(body).unwrap()),
        )
        .await
        .unwrap();
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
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
    assert!(matches!(
        report(
            State(state.clone()),
            AuthenticatedCaller(caller),
            Json(serde_json::from_value(selection_without_operation).unwrap()),
        )
        .await,
        Err(ConnectionError::Invalid)
    ));
    let stranger = Caller::new(SubjectId::new("stranger"), Authorization::none());
    assert!(matches!(
        report(
            State(state),
            AuthenticatedCaller(stranger),
            Json(serde_json::from_value(requested).unwrap()),
        )
        .await,
        Err(ConnectionError::NotFound)
    ));
}

#[tokio::test]
async fn repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection() {
    use crate::trigger::GithubRepositoryFixture;
    use serde_json::{json, Value};

    let fixture_provider = GithubRepositoryFixture::start().await;
    fixture_provider.set_default_private_read(false);
    let (mut state, owner) = repository_fixture();
    state.configure_repository_for_test(fixture_provider.broker(), true);
    let state = Arc::new(state);
    let body = json!({
        "target": target(),
        "github_operation": "private_repository_read",
        "github_connection_id": "selected"
    });
    let foreign = Caller::new(SubjectId::new("stranger"), Authorization::none());
    assert!(matches!(
        report(
            State(state.clone()),
            AuthenticatedCaller(foreign),
            Json(serde_json::from_value(body.clone()).unwrap())
        )
        .await,
        Err(ConnectionError::NotFound)
    ));
    assert_eq!(fixture_provider.provider_reads(), 0);

    let response = report(
        State(state),
        AuthenticatedCaller(owner),
        Json(serde_json::from_value(body).unwrap()),
    )
    .await
    .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 8192)
        .await
        .unwrap();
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
