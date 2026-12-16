use super::*;
use crate::auth::polling;
use std::time::{SystemTime, UNIX_EPOCH};

async fn receipt(f: &Fixture, seconds: u64, permission: &str) {
    let expiry = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + seconds;
    *f.control.introspection_body.write().await = Some(json!({
        "active":true, "sub":"fixture-owner", "exp":expiry, "token_type":"access",
        "permissions":["cma:sandbox:use",permission]
    }));
}

async fn admit(f: &Fixture, token: &str, usage: BearerUse) -> bool {
    identity::request_for_bearer_use(&f.auth, token.to_owned(), usage)
        .await
        .unwrap()
        .is_some()
}

fn calls(f: &Fixture) -> usize {
    f.control.introspection_calls.load(Ordering::SeqCst)
}

#[tokio::test]
async fn http_poll_reuses_only_the_current_login_and_still_checks_each_post() {
    use crate::auth::{
        persistence::{BrowserLogin, DurableSubjectTokens, SecretValue, SubjectAuthState},
        Profile, AUTH_COOKIE_DOMAIN,
    };
    use axum::{body::Body, http::Request, middleware::from_fn_with_state, Extension};
    use base64::Engine as _;
    use layer1_public::AuthenticatedSubject;
    use tower::ServiceExt;
    async fn subject(owner: Option<Extension<AuthenticatedSubject>>) -> Result<String, StatusCode> {
        owner
            .map(|Extension(owner)| owner.0.as_str().to_owned())
            .ok_or(StatusCode::UNAUTHORIZED)
    }
    let f = Fixture::new().await;
    receipt(&f, 120, "cma:sandbox:create").await;
    let id = SecretDigest::identify(AUTH_COOKIE_DOMAIN, "fixture-login");
    let subject_id = layer2_core::SubjectId::new("fixture-owner");
    let expires_at = SystemTime::now() + Duration::from_secs(120);
    let claims = json!({"token_type":"access","client_id":"fixture-client"});
    let token = format!(
        "e30.{}.fixture",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    f.auth
        .store
        .put_browser_login(BrowserLogin {
            id: id.clone(),
            subject: subject_id.clone(),
            expires_at,
        })
        .await
        .unwrap();
    let state = SubjectAuthState::new(
        subject_id,
        layer2_core::Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(token),
            refresh_token: None,
            expires_at,
        }),
    );
    assert!(f.auth.store.insert_subject(state).await.unwrap());
    let app = Router::new()
        .route("/api/v1/sandboxes/{id}", get(subject))
        .route("/api/v1/agent-lifecycle/{id}", get(subject))
        .route("/api/v1/agents", get(subject))
        .route("/api/v1/agents/{id}/transcript", get(subject))
        .route(
            "/api/v2/agents/{agent_id}/queued-inputs",
            get(subject).post(subject),
        )
        .route("/api/v2/responses", post(subject))
        .layer(from_fn_with_state(
            f.auth.clone(),
            crate::auth::middleware::attach_subject,
        ));
    for (name, value) in [
        ("authorization", "Bearer test-access"),
        ("cookie", "cma_session=fixture-login"),
    ] {
        let before = calls(&f);
        for (method, path, checks) in [
            ("POST", "/api/v2/agents/a/queued-inputs", 1),
            ("GET", "/api/v2/agents/a/queued-inputs", 1),
            ("POST", "/api/v2/agents/a/queued-inputs", 2),
            ("GET", "/api/v1/sandboxes/a?shared=true", 3),
            ("GET", "/api/v1/sandboxes/a?organization=fixture", 4),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header(name, value)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{name} {method} {path}");
            assert_eq!(calls(&f) - before, checks, "{name} {method} {path}");
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(31)).await;
        tokio::time::resume();
        let before = calls(&f);
        for path in [
            "/api/v1/agents",
            "/api/v1/sandboxes/a",
            "/api/v1/agent-lifecycle/op1",
            "/api/v1/agent-lifecycle/op1",
            "/api/v1/agents/a/transcript",
            "/api/v2/agents/a/queued-inputs",
        ] {
            let r = app
                .clone()
                .oneshot(
                    Request::get(path)
                        .header(name, value)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                r.status(),
                StatusCode::OK,
                "{name} {path} {:?}",
                axum::body::to_bytes(r.into_body(), 1024).await
            );
        }
        assert_eq!(calls(&f) - before, 1, "{name}");
        for _ in 0..2 {
            let r = app
                .clone()
                .oneshot(
                    Request::post("/api/v2/responses")
                        .header(name, value)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }
        assert_eq!(calls(&f) - before, 3);
    }
    f.auth.store.delete_browser_login(&id).await.unwrap();
    let r = app
        .oneshot(
            Request::get("/api/v1/sandboxes/a")
                .header("cookie", "cma_session=fixture-login")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_late_poll_joining_a_control_does_not_restart_the_receipt_clock() {
    let f = Fixture::new().await;
    receipt(&f, 120, "cma:sandbox:create").await;
    let token = "fixture-overlap";
    let gate = f.block().await;
    let auth = f.auth.clone();
    let control = tokio::spawn(async move {
        identity::request_for_bearer_use(&auth, token.to_owned(), BearerUse::Request).await
    });
    f.arrived(1).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::time::resume();
    let auth = f.auth.clone();
    let poll = tokio::spawn(async move {
        identity::request_for_bearer_use(&auth, token.to_owned(), BearerUse::Poll).await
    });
    f.callers(token, 2).await;
    *f.control.gate.write().await = None;
    gate.release.add_permits(1);
    assert!(control.await.unwrap().unwrap().is_some());
    assert!(poll.await.unwrap().unwrap().is_some());
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 1);
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(29_200)).await;
    tokio::time::resume();
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 2);
}

#[tokio::test]
async fn personal_polls_after_live_checks_stay_with_their_token_and_member() {
    let mut fleet = Vec::new();
    for _ in 0..5 {
        fleet.push(Fixture::new().await);
    }
    for user in 0..100 {
        let f = &fleet[user % fleet.len()];
        let token = format!("fixture-token-{user}");
        let owner = format!("fixture-owner-{user}");
        receipt(f, 120, "cma:sandbox:create").await;
        f.control.introspection_body.write().await.as_mut().unwrap()["sub"] = json!(owner);
        let usage = if user < 50 {
            BearerUse::Read
        } else {
            BearerUse::Request
        };
        assert!(admit(f, &token, usage).await);
    }
    for user in 0..100 {
        let token = format!("fixture-token-{user}");
        let owner = format!("fixture-owner-{user}");
        let f = &fleet[user % fleet.len()];
        f.control.introspection_body.write().await.as_mut().unwrap()["sub"] = json!(owner);
        let request = identity::request_for_bearer_use(&f.auth, token, BearerUse::Poll)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request.subject.as_str(), owner);
    }
    assert_eq!(fleet.iter().map(calls).sum::<usize>(), 100);
    // A different member must contact the provider for this same token.
    let other = &fleet[1];
    *other.control.introspection_body.write().await = Some(json!({"active":false}));
    assert!(!admit(other, "fixture-token-0", BearerUse::Poll).await);
    assert_eq!(fleet.iter().map(calls).sum::<usize>(), 101);
}

#[tokio::test]
async fn repeated_reads_for_ten_tokens_across_five_members_reduce_provider_traffic() {
    let mut fleet = Vec::new();
    for _ in 0..5 {
        let f = Fixture::new().await;
        receipt(&f, 120, "cma:sandbox:create").await;
        fleet.push(f);
    }
    for user in 0..10 {
        let token = format!("fixture-{user}");
        assert!(admit(&fleet[user % 5], &token, BearerUse::Profile).await);
        for request in 0..30 {
            if request == 15 {
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(24)).await;
                tokio::time::resume();
            }
            assert!(admit(&fleet[(user + request) % 5], &token, BearerUse::Poll).await);
        }
    }
    let checks = fleet.iter().map(calls).sum::<usize>();
    let profiles = fleet
        .iter()
        .map(|f| f.control.userinfo_calls.load(Ordering::SeqCst))
        .sum::<usize>();
    assert_eq!((checks, profiles), (50, 10));
    assert!((checks + profiles) * 5 <= 320);
}

#[tokio::test]
async fn poll_does_not_extend_expiry_and_observed_revocation_fences_each_read() {
    let f = Fixture::new().await;
    let token = "fixture-ordinary";
    receipt(&f, 120, "cma:sandbox:create").await;
    assert!(admit(&f, token, BearerUse::Poll).await);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(28)).await;
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 1);
    tokio::time::advance(Duration::from_secs(3)).await;
    tokio::time::resume();
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 2);
    f.auth.identity_store.invalidate_token(token);
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 3);
    f.auth.bearer_verifications.detach(token).await;
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 4);
    assert!(admit(&f, token, BearerUse::Submission).await);
    assert!(admit(&f, token, BearerUse::Read).await);
    assert_eq!(calls(&f), 6);
    *f.control.introspection_body.write().await = Some(json!({"active":false}));
    assert!(!admit(&f, token, BearerUse::Request).await);
    assert!(!admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 8);
}

#[tokio::test]
async fn a_control_cannot_leave_prior_poll_permissions_after_a_change_or_failure() {
    let f = Fixture::new().await;
    let token = "fixture-permissions";
    receipt(&f, 120, "cma:sandbox:create").await;
    assert!(admit(&f, token, BearerUse::Request).await);
    assert!(admit(&f, token, BearerUse::Poll).await);
    assert_eq!(calls(&f), 1);
    f.control.introspection_body.write().await.as_mut().unwrap()["permissions"] = json!([]);
    for usage in [BearerUse::Request, BearerUse::Poll] {
        let request = identity::request_for_bearer_use(&f.auth, token.to_owned(), usage)
            .await
            .unwrap()
            .unwrap();
        assert!(!request
            .authorization
            .allows(layer2_core::Capability::UseOwnSandboxes));
    }
    assert_eq!(calls(&f), 3);
    receipt(&f, 120, "cma:sandbox:create").await;
    assert!(admit(&f, token, BearerUse::Request).await);
    f.control.status.store(429, Ordering::SeqCst);
    for usage in [BearerUse::Request, BearerUse::Poll] {
        assert!(
            identity::request_for_bearer_use(&f.auth, token.to_owned(), usage)
                .await
                .is_err()
        );
    }
    // The poll observes the control's provider backoff, never its previous grant.
    assert_eq!(calls(&f), 5);
}

#[tokio::test]
async fn poll_never_uses_expired_undated_or_privileged_evidence() {
    let f = Fixture::new().await;
    for _ in 0..2 {
        assert!(admit(&f, "undated", BearerUse::Poll).await);
    }
    receipt(&f, 120, "cma:*").await;
    for _ in 0..2 {
        assert!(admit(&f, "privileged", BearerUse::Poll).await);
    }
    assert_eq!(calls(&f), 4);
    receipt(&f, 3, "cma:sandbox:create").await;
    assert!(admit(&f, "short", BearerUse::Poll).await);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(4)).await;
    tokio::time::resume();
    *f.control.introspection_body.write().await = Some(json!({"active":false}));
    assert!(!admit(&f, "short", BearerUse::Poll).await);
    assert_eq!(calls(&f), 6);
}

#[test]
fn polling_is_scoped_to_matched_get_routes() {
    let route = "/api/v1/agents/{id}/transcript";
    assert!(polling::eligible("GET", route, Some("after=10")));
    for verb in ["DELETE", "POST", "PATCH", "HEAD"] {
        assert!(!polling::eligible(verb, route, None));
    }
    for q in ["%6Frganization=fixture", "shared=true"] {
        assert!(!polling::eligible("GET", route, Some(q)));
    }
    for denied in [
        "/api/v1/agent-lifecycle/{id}/cancel",
        "/api/v1/admin/settings",
        "/api/v1/agents/{id}/files/content",
        "/api/v2/agents/{agent_id}/events",
        "/auth/session",
        "/api/v1/agents/untrusted/transcript",
    ] {
        assert!(!polling::eligible("GET", denied, None));
    }
}
