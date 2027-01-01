use super::scoped_oauth::{bearer_session, scoped_fixture, RESOURCE};
use super::*;
use axum::{body::Body, http::Request};
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use layer1_public::{agent_page::AgentPageOrigin, responses::v2};
use layer2_core::sandbox::{store::PageRequest, AgentReadService};
use tower::ServiceExt as _;

async fn submit_refused_response(
    fixture: &ResourceFixture,
    credential: &str,
) -> (StatusCode, Value) {
    let auth = fixture.identity.auth.clone();
    let reads = AgentReadService::new(
        fixture.store.clone(),
        Arc::new(crate::projections::UnavailableSandboxResources),
    )
    .with_resource_access(Arc::new(fixture.access.clone()));
    let response = v2::router(v2::ResponsesV2State::new(
        AgentPageOrigin::new("https://cma.example").unwrap(),
        service(fixture, auth.clone()),
        reads,
    ))
    .layer(axum::middleware::from_fn_with_state(
        auth,
        crate::auth::attach_subject,
    ))
    .oneshot(
        Request::post("/api/v2/agents/agent/responses")
            .header(header::AUTHORIZATION, format!("Bearer {credential}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", "new-input")
            .body(Body::from(r#"{"input":"Continue","stream":true}"#))
            .unwrap(),
    )
    .await
    .unwrap();
    let status = response.status();
    assert!(
        status.is_client_error() || status.is_server_error(),
        "{status}"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 16384)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(credential));
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn assert_session_readiness(fixture: &ResourceFixture, credential: &str, expected: bool) {
    let (status, session) = bearer_session(fixture, credential).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["authenticated"], true);
    assert_eq!(session["subject"], "owner");
    assert_eq!(session["api_commands"], expected);
}

#[tokio::test]
async fn ordinary_key_readiness_matches_admission_before_and_after_permission_withdrawal() {
    for (credential, expiry) in [
        ("nyx_fixture-key", Some(future_expiry())),
        ("nyxid_ag_fixture-key", None),
    ] {
        let mut fixture = ResourceFixture::with_owner("owner").await;
        fixture.identity.auth = AuthState::with_store(
            crate::auth::http_projection::PROJECTION,
            fixture.identity.auth.fixture_mode().clone(),
            None,
            fixture.identity.store.clone(),
        )
        .with_agent_key_service(Some("cma-service".into()));
        let mut evidence = json!({
            "active":true, "sub":"owner", "token_type":"api_key", "aud":"cma-service",
            "scope":"proxy", "permissions":["cma:sandbox:use"],
        });
        if let Some(expiry) = expiry {
            evidence["exp"] = json!(expiry);
        }
        *fixture.identity.control.introspection.write().await = Reply::json(evidence.clone());
        let login = fixture
            .identity
            .store
            .subject(&SubjectId::new("owner"))
            .await
            .unwrap()
            .unwrap();
        assert_session_readiness(&fixture, credential, true).await;
        let command = admitted(&fixture, credential, "first-input").await;
        assert!(command
            .receipt
            .envelope
            .authorization
            .authority_id
            .starts_with("api:"));

        evidence["permissions"] = json!([]);
        *fixture.identity.control.introspection.write().await = Reply::json(evidence);
        assert_session_readiness(&fixture, credential, false).await;
        let (status, body) = submit_refused_response(&fixture, credential).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "response_not_found");
        assert_eq!(
            fixture
                .store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items,
            vec![command]
        );
        fixture.identity.assert_unchanged(&login).await;
    }
}

#[tokio::test]
async fn oauth_identity_without_advertised_introspection_cannot_admit_a_response() {
    let (fixture, credential) = scoped_fixture("owner", Some(RESOURCE)).await;
    let mut metadata = fixture.identity.auth.metadata().await.unwrap();
    metadata.introspection_endpoint = None;
    *fixture.identity.auth.fixture_metadata().write().await = Some(metadata);

    assert_session_readiness(&fixture, &credential, false).await;
    let (status, body) = submit_refused_response(&fixture, &credential).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "command_authority_required");
    assert!(fixture
        .store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn oauth_provider_refusal_and_incomplete_evidence_keep_distinct_http_errors() {
    let (fixture, credential) = scoped_fixture("owner", Some(RESOURCE)).await;
    let original: Value =
        serde_json::from_str(&fixture.identity.control.introspection.read().await.body).unwrap();
    for (claim, value, session_expected, command_expected, error_code) in [
        (
            "active",
            Some(json!(false)),
            StatusCode::UNAUTHORIZED,
            StatusCode::UNAUTHORIZED,
            "authentication_required",
        ),
        // /auth/session checks the profile against introspection. Command
        // admission uses the introspected subject, which cannot see this Agent.
        (
            "sub",
            Some(json!("different-subject")),
            StatusCode::UNAUTHORIZED,
            StatusCode::NOT_FOUND,
            "response_not_found",
        ),
        (
            "permissions",
            None,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE,
            "store_failed",
        ),
    ] {
        let mut evidence = original.clone();
        if let Some(value) = value {
            evidence[claim] = value;
        } else {
            evidence.as_object_mut().unwrap().remove(claim).unwrap();
        }
        *fixture.identity.control.introspection.write().await = Reply::json(evidence);

        let (session_status, session) = bearer_session(&fixture, &credential).await;
        assert_eq!(session_status, session_expected, "{claim}");
        assert!(session.get("api_commands").is_none(), "{claim}");
        let (command_status, command) = submit_refused_response(&fixture, &credential).await;
        assert_eq!(command_status, command_expected, "{claim}");
        if session_expected == StatusCode::UNAUTHORIZED {
            assert_eq!(session["authenticated"], false);
            assert_eq!(command["error"]["code"], error_code);
        } else {
            assert_eq!(session["code"], error_code);
            assert_eq!(command["code"], error_code);
            assert_eq!(command["retryable"], false);
        }
    }
    assert!(fixture
        .store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}
