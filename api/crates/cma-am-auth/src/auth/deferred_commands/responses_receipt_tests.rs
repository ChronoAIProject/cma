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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct Standing {
    reads: AtomicUsize,
    frozen: AtomicBool,
    failed: AtomicBool,
}

#[async_trait::async_trait]
impl layer2_core::account_deletion::AccountStanding for Standing {
    async fn erasing(
        &self,
        subject: &SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        assert_eq!(subject, &SubjectId::new("owner"));
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.failed.load(Ordering::SeqCst) {
            return Err(layer2_core::account_deletion::AccountDeletionError::Unavailable);
        }
        Ok(self.frozen.load(Ordering::SeqCst))
    }
}

#[test]
fn browser_command_verification() {
    run_on_large_stack(browser_command_verification_inner);
}

async fn browser_command_verification_inner() {
    use layer2_core::sandbox::{
        agent_io::*, AgentOperationService, AgentRuntimeConnection, AgentRuntimeError,
        AgentRuntimeRegistry, AgentRuntimeTarget,
    };
    use layer2_core::{AgentId, RuntimeCapabilities, RuntimeCapability};
    use std::sync::{atomic::Ordering, Arc};

    struct Runtime;
    #[async_trait::async_trait]
    impl AgentRuntimeRegistry for Runtime {
        async fn resolve(
            &self,
            _: &AgentRuntimeTarget,
        ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
            Ok(AgentRuntimeConnection {
                capabilities: RuntimeCapabilities::new([
                    RuntimeCapability::Conversation,
                    RuntimeCapability::Interrupt,
                ]),
                input: layer2_core::sandbox::AgentRuntimeInputSender::spawn(4, |_| async {
                    Ok(())
                }),
            })
        }
        async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
            Ok(())
        }
    }

    let mut measurements = Vec::new();
    for action in ["controls", "interrupt"] {
        let standing = Arc::new(Standing::default());
        let (h, _) = ResponsesHarness::with_standing(standing.clone()).await;
        let calls = || h.auth_fixture.provider.requests.swap(0, Ordering::SeqCst);
        let body = json!({"stream": true, "input": "first"});
        let mut request = h.request(
            Method::POST,
            "/api/v2/agents/agt_fixture/responses",
            Some("first"),
            Some(body),
        );
        request
            .headers_mut()
            .insert("prefer", "return=minimal".parse().unwrap());
        let accepted = h.send(request).await;
        assert_eq!(accepted.status(), StatusCode::NO_CONTENT);
        let response = accepted.headers()["x-cma-response-id"].to_str().unwrap();
        let command = accepted.headers()["x-cma-command-id"].to_str().unwrap();
        let submit = calls();
        let send_reads = standing.reads.load(Ordering::SeqCst);
        let now = SystemTime::now();
        let claimed = h
            .sandbox_store
            .claim_next_command(CommandClaimRequest {
                agent_id: AgentId("agt_fixture".into()),
                holder: "test-worker".into(),
                now: layer2_core::rfc3339_at(now),
                expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
            })
            .await
            .unwrap()
            .unwrap();
        AgentOperationService::new(h.sandbox_store.clone(), Arc::new(Runtime))
            .execute_claimed_command(&caller(), &claimed)
            .await
            .unwrap();
        h.sandbox_store
            .release_command_claim(
                &claimed.work.lease.as_ref().unwrap().claim,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        let base = format!("/api/v2/agents/agt_fixture/responses/{response}");
        for path in [
            format!("/api/v2/commands/{command}"),
            "/api/v2/agents/agt_fixture/queued-inputs".into(),
            "/api/v2/agents/agt_fixture/command-reviews".into(),
        ] {
            let (http, _) = h.json(Method::GET, &path, None, None).await;
            assert_eq!(http, StatusCode::OK);
            assert_eq!(calls(), 2, "read {path}");
        }
        let (http, observed) = h
            .json(Method::GET, &format!("{base}/controls"), None, None)
            .await;
        assert_eq!(http, StatusCode::OK);
        assert_eq!(calls(), 2);
        let mut body = json!({"turn_sequence":observed["target"]["turn_sequence"],
            "expected_agent_revision":observed["agent_revision"]});
        if action == "interrupt" {
            body["text"] = json!("next");
        } else {
            body["command"] = json!({"type":"cancel"});
        }
        standing.reads.store(0, Ordering::SeqCst);
        let (http, _) = h
            .json(
                Method::POST,
                &format!("{base}/{action}"),
                Some("action"),
                Some(body),
            )
            .await;
        assert_eq!(http, StatusCode::ACCEPTED);
        // One userinfo and one introspection per independent browser request.
        assert_eq!([submit, calls()], [2, 2], "send and {action}");
        let action_reads = standing.reads.load(Ordering::SeqCst);
        measurements.push((action, send_reads, action_reads));
    }
    assert_eq!(measurements, [("controls", 2, 2), ("interrupt", 2, 3)]);
}

#[test]
fn browser_command_standing_refuses_frozen_or_failed_openings_without_admission() {
    run_on_large_stack(|| async {
        use layer2_core::sandbox::{agent_io::AgentCommandWorkerStore, store::PageRequest};
        use std::sync::Arc;

        let standing = Arc::new(Standing::default());
        let (h, _) = ResponsesHarness::with_standing(standing.clone()).await;
        let path = "/api/v2/agents/agt_fixture/responses";
        let page = PageRequest::default();
        let work = || h.sandbox_store.command_work_page(&page);
        let body = json!({"stream":true,"input":"start"});
        let send = || h.request(Method::POST, path, Some("same"), Some(body.clone()));
        let gate = Arc::new(Gate::default());
        let mut request = send();
        let delayed = gate.clone();
        let text = body.to_string();
        *request.body_mut() = Body::from_stream(futures_util::stream::once(async move {
            delayed.reached.notify_one();
            delayed.release.notified().await;
            Ok::<_, std::convert::Infallible>(text)
        }));
        let pending = tokio::spawn(h.send(request));
        reached(&gate).await;
        standing.frozen.store(true, Ordering::SeqCst);
        gate.release.notify_one();
        assert_eq!(pending.await.unwrap().status(), StatusCode::FORBIDDEN);
        assert!(work().await.unwrap().items.is_empty());
        standing.frozen.store(false, Ordering::SeqCst);
        standing.failed.store(true, Ordering::SeqCst);
        for request in [send(), h.request(Method::POST, path, None, None)] {
            let response = h.send(request).await;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
        assert!(work().await.unwrap().items.is_empty());
        standing.failed.store(false, Ordering::SeqCst);
        let first = h.admit_ids("same", &body).await;
        standing.frozen.store(true, Ordering::SeqCst);
        assert_eq!(h.send(send()).await.status(), StatusCode::FORBIDDEN);
        standing.frozen.store(false, Ordering::SeqCst);
        assert_eq!(h.admit_ids("same", &body).await, first);
        assert_eq!(work().await.unwrap().items.len(), 1);
    });
}

#[test]
fn browser_command_verification_does_not_survive_admission() {
    run_on_large_stack(|| async {
        use std::sync::atomic::Ordering;
        let (h, _) = ResponsesHarness::new().await;
        let body = json!({"stream": true, "input": "pending"});
        h.admit_ids("pending", &body).await;
        let record = h.queued_head().await;
        h.auth_fixture.set_introspection(StatusCode::OK, &[]).await;
        let calls = &h.auth_fixture.provider.requests;
        calls.store(0, Ordering::SeqCst);
        let deferred = h
            .auth_fixture
            .auth
            .authorize_resource_command(&h.access, &record.receipt.envelope)
            .await;
        assert!(deferred.is_err());
        assert_eq!(calls.swap(0, Ordering::SeqCst), 2);
        let denied = h
            .send(h.request(
                Method::POST,
                "/api/v2/agents/agt_fixture/responses",
                Some("later"),
                Some(body),
            ))
            .await;
        assert!(!denied.status().is_success());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    });
}

#[test]
fn browser_command_verification_checks_custody_after_waiting_for_input() {
    run_on_large_stack(|| async {
        use crate::auth::persistence::SecretDigest;
        use layer2_core::sandbox::{agent_io::AgentCommandWorkerStore, store::PageRequest};
        use std::sync::atomic::Ordering;
        for change in [
            "logout",
            "rotate",
            "relogin",
            "invalidate",
            "wait",
            "revoke",
        ] {
            let (h, mut state) = ResponsesHarness::new().await;
            let mut request = h.request(
                Method::POST,
                "/api/v2/agents/agt_fixture/responses",
                Some("admit"),
                Some(json!({})),
            );
            // Body extraction starts after ingress authentication and before admission.
            let gate = std::sync::Arc::new(Gate::default());
            let body = gate.clone();
            *request.body_mut() = Body::from_stream(futures_util::stream::once(async move {
                body.reached.notify_one();
                body.release.notified().await;
                Ok::<_, std::convert::Infallible>(
                    json!({"stream":true,"input":"start"}).to_string(),
                )
            }));
            let pending = tokio::spawn(h.send(request));
            reached(&gate).await;
            let f = &h.auth_fixture;
            assert_eq!(f.provider.requests.load(Ordering::SeqCst), 2);
            match change {
                "logout" => f
                    .store
                    .delete_browser_login(&SecretDigest::identify(
                        crate::auth::AUTH_COOKIE_DOMAIN,
                        h.cookie.split_once('=').unwrap().1,
                    ))
                    .await
                    .unwrap(),
                "rotate" => {
                    advance(&mut state, ROTATED);
                    f.store.put_subject(state).await.unwrap();
                }
                "relogin" => {
                    state.incarnation = "new-login".into();
                    state.revision += 1;
                    f.store.put_subject(state).await.unwrap();
                }
                "invalidate" => f.auth.identity_store.invalidate_token(INITIAL),
                "wait" | "revoke" => {
                    tokio::time::pause();
                    tokio::time::advance(cookie_authorization::PROVIDER_VERIFICATION_TIMEOUT).await;
                    tokio::time::resume();
                    if change == "revoke" {
                        f.set_introspection(StatusCode::OK, &[]).await;
                    }
                }
                _ => unreachable!(),
            }
            gate.release.notify_one();
            let response = pending.await.unwrap();
            let accepted = change == "wait";
            assert_eq!(response.status().is_success(), accepted, "{change}");
            assert_eq!(
                f.provider.requests.load(Ordering::SeqCst),
                if matches!(change, "wait" | "revoke") {
                    4
                } else {
                    2
                },
                "{change}"
            );
            let work = h
                .sandbox_store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap();
            assert_eq!(work.items.len(), usize::from(accepted), "{change}");
        }
    });
}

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
