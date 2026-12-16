use super::*;
use crate::auth::{
    persistence::{BrowserLogin, DurableSubjectTokens, SecretValue, SubjectAuthState},
    Profile, AUTH_COOKIE_DOMAIN,
};
use axum::{body::Body, http::Request, middleware::from_fn_with_state};
use base64::Engine;
use layer2_core::{Authorization, SubjectId};
use std::time::SystemTime;
use tower::ServiceExt;

fn token(body: serde_json::Value) -> String {
    let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(body.to_string());
    format!("e30.{body}.fixture")
}

fn ordinary() -> String {
    token(json!({"token_type":"access","client_id":"fixture-client","sub":"fixture-owner"}))
}

fn active() -> serde_json::Value {
    json!({"active":true,"token_type":"access","sub":"fixture-owner","permissions":["cma:sandbox:use"],
        "exp":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs()+3600})
}

async fn browser(f: &Fixture, access: String) -> Router {
    let login = BrowserLogin {
        id: SecretDigest::identify(AUTH_COOKIE_DOMAIN, "fixture-browser"),
        subject: SubjectId::new("fixture-owner"),
        expires_at: SystemTime::now() + Duration::from_secs(3600),
    };
    let state = SubjectAuthState::new(
        login.subject.clone(),
        Authorization::none(),
        Profile::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(access),
            refresh_token: None,
            expires_at: login.expires_at,
        }),
    );
    f.auth.store.put_browser_login(login).await.unwrap();
    assert!(f.auth.store.insert_subject(state).await.unwrap());
    *f.control.introspection_body.write().await = Some(active());
    *f.control.userinfo_body.write().await = Some(json!({"sub":"fixture-owner","name":"Alice"}));
    Router::new()
        .fallback(|req: Request<Body>| async move {
            let Some(grant) = req.extensions().get::<Authorization>() else {
                return StatusCode::UNAUTHORIZED;
            };
            if req.uri().path() == "/auth/session" {
                assert_eq!(
                    req.extensions()
                        .get::<Profile>()
                        .unwrap()
                        .display_name
                        .as_deref(),
                    Some("Alice")
                );
            }
            if grant == &Authorization::none() {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::OK
            }
        })
        .layer(from_fn_with_state(
            f.auth.clone(),
            crate::auth::middleware::attach_subject,
        ))
}

async fn send(app: &Router, method: &str, path: &str) -> StatusCode {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("cookie", "cma_session=fixture-browser")
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn ordinary_cookie_reads_verify_current_permissions_without_fetching_profiles() {
    let f = Fixture::new().await;
    let app = browser(&f, ordinary()).await;
    for (method, path, profiles) in [
        ("GET", "/api/v1/account/quota", 0),
        ("GET", "/api/v1/agents", 0),
        ("HEAD", "/api/v1/workspaces/example", 0),
        ("GET", "/auth/session", 1),
        ("POST", "/api/v1/agents", 2),
    ] {
        assert_eq!(send(&app, method, path).await, StatusCode::OK);
        assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), profiles);
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 5);
    f.control.introspection_body.write().await.as_mut().unwrap()["permissions"] = json!([]);
    assert_eq!(
        send(&app, "GET", "/api/v1/agents").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_session_concurrent_with_a_read_gets_a_live_profile() {
    let f = Fixture::new().await;
    let app = browser(&f, ordinary()).await;
    let gate = f.block().await;
    let read = send(&app, "GET", "/api/v1/agents");
    tokio::pin!(read);
    assert!(futures_util::poll!(&mut read).is_pending());
    tokio::select! {
        _ = f.arrived(1) => {},
        _ = &mut read => panic!("read completed before live verification"),
    }
    let session = send(&app, "GET", "/auth/session");
    tokio::pin!(session);
    assert!(futures_util::poll!(&mut session).is_pending());
    gate.release.add_permits(2);
    assert_eq!(
        tokio::join!(read, session),
        (StatusCode::OK, StatusCode::OK)
    );
    assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn logout_or_rotation_during_a_read_cannot_reuse_old_permissions() {
    for rotate in [false, true] {
        let f = Fixture::new().await;
        let app = browser(&f, ordinary()).await;
        let gate = f.block().await;
        let pending = tokio::spawn(async move { send(&app, "GET", "/api/v1/agents").await });
        f.arrived(1).await;
        *f.control.gate.write().await = None;
        if rotate {
            let old = f
                .auth
                .store
                .subject(&SubjectId::new("fixture-owner"))
                .await
                .unwrap()
                .unwrap();
            let mut next = old.clone();
            next.revision += 1;
            next.token_generation += 1;
            next.tokens.as_mut().unwrap().access_token =
                SecretValue::new("fixture-successor".into());
            assert!(f
                .auth
                .store
                .replace_subject(&old.incarnation, old.revision, next)
                .await
                .unwrap());
            *f.control.userinfo_body.write().await = Some(json!({"sub":"different-owner"}));
        } else {
            f.auth
                .store
                .delete_browser_login(&SecretDigest::identify(
                    AUTH_COOKIE_DOMAIN,
                    "fixture-browser",
                ))
                .await
                .unwrap();
        }
        gate.release.add_permits(1);
        assert_eq!(pending.await.unwrap(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            f.control.userinfo_calls.load(Ordering::SeqCst),
            usize::from(rotate)
        );
    }
}

#[tokio::test]
async fn opaque_foreign_delegated_or_bound_credentials_keep_both_provider_checks() {
    for credential in [
        "opaque".into(),
        token(json!({"token_type":"access","client_id":"other"})),
        token(json!({"token_type":"access","client_id":"fixture-client","act":{"sub":"other"}})),
        token(json!({"token_type":"access","client_id":"fixture-client","cnf":{"jkt":"required"}})),
    ] {
        let f = Fixture::new().await;
        let app = browser(&f, credential).await;
        *f.control.userinfo_body.write().await = Some(json!({"sub":"different-owner"}));
        assert_eq!(
            send(&app, "GET", "/api/v1/agents").await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(f.control.userinfo_calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn ordinary_cookie_reads_fail_closed_on_missing_or_invalid_live_evidence() {
    let f = Fixture::new().await;
    let app = browser(&f, ordinary()).await;
    for (field, value) in [
        ("active", json!(false)),
        ("sub", json!("other-owner")),
        ("sub", json!(null)),
        ("permissions", json!(null)),
        ("token_type", json!("refresh")),
        ("exp", json!(1)),
        ("exp", json!(null)),
    ] {
        let mut body = active();
        body[field] = value;
        *f.control.introspection_body.write().await = Some(body);
        assert!(
            !send(&app, "GET", "/api/v1/agents").await.is_success(),
            "{field}"
        );
    }
}
