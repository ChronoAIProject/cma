use std::time::{Duration, SystemTime};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
};
use layer2_core::SubjectId;
use serde_json::json;
use tower::ServiceExt;

use super::responses_receipt_fixture::*;
use super::test_fixture::*;
use super::*;
use crate::auth::persistence::{AuthStore, SecretValue};

#[test]
fn browser_receipt_and_exact_retry_reconcile_across_renewal_rotation_and_relogin() {
    run_on_large_stack(
        browser_receipt_and_exact_retry_reconcile_across_renewal_rotation_and_relogin_inner,
    );
}

async fn browser_receipt_and_exact_retry_reconcile_across_renewal_rotation_and_relogin_inner() {
    let (h, mut state) = ResponsesHarness::new().await;
    let body = json!({"stream": true, "input": "Reconcile this response"});
    let submit_path = "/api/v2/agents/agt_fixture/responses";
    let receipt_path = "/api/v2/agents/agt_fixture/responses/receipt";

    let (response_id, command_id) = h.admit_ids("key-4530", &body).await;
    let record = h.queued_head().await;

    // Concurrent same-incarnation rotation during deferred authorization succeeds.
    let gate = h
        .auth_fixture
        .hold_introspection(StatusCode::UNAUTHORIZED, &["cma:sandbox:use"])
        .await;
    let auth = h.auth_fixture.auth.clone();
    let access = h.access.clone();
    let env = record.receipt.envelope.clone();
    let deferred =
        tokio::spawn(async move { auth.authorize_resource_command(&access, &env).await });
    reached(&gate).await;
    advance(&mut state, ROTATED);
    h.auth_fixture
        .store
        .put_subject(state.clone())
        .await
        .unwrap();
    h.auth_fixture
        .set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    gate.release.notify_one();
    deferred.await.unwrap().unwrap();

    // Settle the attempt as AuthorityRevoked with no turn.
    h.reject_authority(&record).await;

    // Token due for renewal is refreshed by the browser session on receipt lookup
    // and reconciles the terminal failure within the same sign-in incarnation.
    state.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(30);
    state.revision += 1;
    h.auth_fixture
        .store
        .put_subject(state.clone())
        .await
        .unwrap();
    *h.auth_fixture.provider.exchange.write().await = Reply::json(json!({
        "access_token": SECOND_ROTATED,
        "refresh_token": "fixture-refresh-2",
        "expires_in": 3600,
    }));
    let (status, receipt) = h
        .json(
            Method::POST,
            receipt_path,
            Some("key-4530"),
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["receipt"]["response_id"], response_id);
    assert_eq!(receipt["receipt"]["command_id"], command_id);
    assert_eq!(receipt["status"], "failed");
    assert_eq!(receipt["failure"], "authority_revoked");
    assert!(receipt["turn_sequence"].is_null());

    // Exact retry under the same valid sign-in reconciles to the original response.
    let replay = h
        .send(h.request(
            Method::POST,
            submit_path,
            Some("key-4530"),
            Some(body.clone()),
        ))
        .await;
    assert_eq!(replay.status(), StatusCode::OK);
    assert_eq!(replay.headers()["x-cma-response-id"], response_id);
    let frames = sse_events(
        &axum::body::to_bytes(replay.into_body(), 65_536)
            .await
            .unwrap(),
    );
    let terminal = frames.last().unwrap();
    assert_eq!(terminal["type"], "response.failed");
    assert_eq!(
        terminal["response"]["error"]["code"],
        "agent_command_authority_revoked"
    );

    // The Responses message-key contract returns 422 for different input (#4945).
    let (status, conflict) = h
        .json(
            Method::POST,
            submit_path,
            Some("key-4530"),
            Some(json!({"stream": true, "input": "Different input"})),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(conflict["error"]["code"], "agent_command_key_conflict");

    // Revoked session is refused for admission and receipt lookup.
    let mut revoked = h
        .auth_fixture
        .store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    revoked.tokens = None;
    revoked.revision += 1;
    h.auth_fixture.store.put_subject(revoked).await.unwrap();
    let (status, _) = h
        .json(Method::POST, receipt_path, Some("key-4530"), Some(body))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // After signing in again (new incarnation), deferred execution of the old
    // command remains Revoked, while reading the settled outcome by ID succeeds.
    h.auth_fixture.seed().await;
    assert!(matches!(
        h.auth_fixture
            .auth
            .authorize_resource_command(&h.access, &record.receipt.envelope)
            .await,
        Err(ResourceCommandAuthorizationError::Custody(
            CommandAuthorizationError::Revoked
        ))
    ));
    let (status, response_view) = h
        .json(
            Method::GET,
            &format!("/api/v2/responses/{response_id}"),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response_view["id"], response_id);
    assert_eq!(response_view["status"], "failed");
    assert_eq!(
        response_view["error"]["code"],
        "agent_command_authority_revoked"
    );
    let (status, command_view) = h
        .json(
            Method::GET,
            &format!("/api/v2/commands/{command_id}"),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(command_view["status"], "failed");
    assert_eq!(command_view["failure"], "authority_revoked");

    // A fresh request after signing in again completes admission and reconciles.
    let fresh_body = json!({"stream": true, "input": "Fresh after relogin"});
    let (fresh_id, _) = h.admit_ids("key-4530-fresh", &fresh_body).await;
    let (status, fresh_receipt) = h
        .json(
            Method::POST,
            receipt_path,
            Some("key-4530-fresh"),
            Some(fresh_body),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fresh_receipt["receipt"]["response_id"], fresh_id);
}

#[test]
fn due_renewal_and_mid_lookup_rotation_behave_actionably_on_responses_routes() {
    run_on_large_stack(
        due_renewal_and_mid_lookup_rotation_behave_actionably_on_responses_routes_inner,
    );
}

async fn due_renewal_and_mid_lookup_rotation_behave_actionably_on_responses_routes_inner() {
    use layer1_public::{AuthenticatedSubject, DelegatedCredential};
    let (h, mut state) = ResponsesHarness::new().await;
    let body = json!({"stream": true, "input": "Check renewal and rotation"});
    let submit_path = "/api/v2/agents/agt_fixture/responses";
    let receipt_path = "/api/v2/agents/agt_fixture/responses/receipt";

    // Admit an initial attempt and settle it as AuthorityRevoked.
    let (response_id, _) = h.admit_ids("key-rot-receipt", &body).await;
    let record = h.queued_head().await;
    h.reject_authority(&record).await;

    // Build an authenticated request context matching middleware output.
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::COOKIE, h.cookie.parse().unwrap());
    let resolved = h
        .auth_fixture
        .auth
        .resolve_request(&headers)
        .await
        .unwrap()
        .unwrap();
    let context = h.auth_fixture.auth.resource_request_context(&resolved);
    let authed_post = |path: &str, key: &str| {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("idempotency-key", key)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        req.extensions_mut().insert(context.clone());
        req.extensions_mut()
            .insert(context.caller.authorization.clone());
        req.extensions_mut()
            .insert(AuthenticatedSubject(context.caller.subject.clone()));
        req.extensions_mut()
            .insert(DelegatedCredential::new(INITIAL.into()));
        req
    };

    // Concurrent same-incarnation rotation during receipt verification succeeds.
    let gate = h
        .auth_fixture
        .hold_introspection(StatusCode::UNAUTHORIZED, &["cma:sandbox:use"])
        .await;
    let raw = h.raw_v2.clone();
    let req = authed_post(receipt_path, "key-rot-receipt");
    let pending = tokio::spawn(async move { raw.oneshot(req).await.unwrap() });
    reached(&gate).await;
    advance(&mut state, ROTATED);
    h.auth_fixture
        .store
        .put_subject(state.clone())
        .await
        .unwrap();
    h.auth_fixture
        .set_introspection(StatusCode::OK, &["cma:sandbox:use"])
        .await;
    gate.release.notify_one();
    let (status, receipt) = read_json(pending.await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["receipt"]["response_id"], response_id);
    assert_eq!(receipt["status"], "failed");
    assert_eq!(receipt["failure"], "authority_revoked");

    // When a retained token enters the renewal window before admission or receipt
    // lookup, both Responses routes return actionable HTTP 401 session_renewal_required.
    state.tokens.as_mut().unwrap().access_token = SecretValue::new(INITIAL.into());
    state.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(30);
    state.revision += 1;
    h.auth_fixture.store.put_subject(state).await.unwrap();
    for path in [submit_path, receipt_path] {
        let raw = h.raw_v2.clone();
        let req = authed_post(path, "key-due");
        let (status, payload) = read_json(
            tokio::spawn(async move { raw.oneshot(req).await.unwrap() })
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "path={path}");
        assert_eq!(
            payload["error"]["code"], "session_renewal_required",
            "path={path}"
        );
    }
}
