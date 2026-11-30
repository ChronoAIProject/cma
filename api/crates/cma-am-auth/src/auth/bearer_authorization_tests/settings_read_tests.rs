use super::*;

use axum::{body::Body, http::Request, middleware, Extension};
use layer1_public::{auth::EffectiveConfigRead, rest::admin::effective_config::PATH};
use tower::ServiceExt;

fn app(fixture: &Fixture) -> Router {
    Router::new()
        .route(
            PATH,
            get(|proof: Option<Extension<EffectiveConfigRead>>| async move {
                if proof.is_some() {
                    StatusCode::OK
                } else {
                    StatusCode::FORBIDDEN
                }
            }),
        )
        .layer(middleware::from_fn_with_state(
            fixture.auth.clone(),
            crate::auth::attach_subject,
        ))
}

#[tokio::test]
async fn settings_read_uses_fresh_exact_bearer_evidence() {
    let fixture = Fixture::new().await;
    let app = app(&fixture);
    let expires = (std::time::SystemTime::now() + Duration::from_secs(60))
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for (active, permissions, resource, expected) in [
        (true, vec!["cma:*"], None, StatusCode::FORBIDDEN),
        (true, vec!["cma:admin:settings"], None, StatusCode::OK),
        (
            true,
            vec!["cma:admin:settings"],
            Some("https://other.example.test"),
            StatusCode::FORBIDDEN,
        ),
        (
            false,
            vec!["cma:admin:settings"],
            None,
            StatusCode::FORBIDDEN,
        ),
    ] {
        *fixture.control.introspection_body.write().await = Some(json!({
            "active": active,
            "sub": "fixture-owner",
            "permissions": permissions,
            "resource": resource,
            "token_type": "access",
            "exp": expires,
        }));
        let result = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(PATH)
                    .header("authorization", "Bearer fixture")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.status(), expected);
    }
}

#[tokio::test]
async fn settings_read_checks_a_current_browser_owner_and_exact_grant() {
    use crate::auth::persistence::{
        AuthStore as _, BrowserLogin, DurableSubjectTokens, SecretDigest, SecretValue,
        SubjectAuthState,
    };
    use crate::auth::profile::Profile;
    use layer2_core::{Authorization, SubjectId};
    use std::time::SystemTime;

    let fixture = Fixture::new().await;
    let now = SystemTime::now();
    let subject = SubjectId::new("fixture-owner");
    let id = SecretDigest::identify("browser-login", "fixture-cookie");
    fixture
        .store
        .put_browser_login(BrowserLogin {
            id: id.clone(),
            subject: subject.clone(),
            expires_at: now + Duration::from_secs(3600),
        })
        .await
        .unwrap();
    fixture
        .store
        .put_subject(SubjectAuthState::new(
            subject,
            Authorization::none(),
            Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-cookie-access".into()),
                refresh_token: None,
                expires_at: now + Duration::from_secs(3600),
            }),
        ))
        .await
        .unwrap();

    let expires = (now + Duration::from_secs(60))
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let app = app(&fixture);
    let send = || {
        app.clone().oneshot(
            Request::builder()
                .uri(PATH)
                .header("cookie", "cma_session=fixture-cookie")
                .body(Body::empty())
                .unwrap(),
        )
    };
    for (permission, expected) in [
        ("cma:admin", StatusCode::FORBIDDEN),
        ("cma:admin:settings", StatusCode::OK),
    ] {
        *fixture.control.introspection_body.write().await = Some(json!({
            "active": true,
            "sub": "fixture-owner",
            "permissions": [permission],
            "token_type": "access",
            "exp": expires,
        }));
        assert_eq!(send().await.unwrap().status(), expected);
    }
    fixture.store.delete_browser_login(&id).await.unwrap();
    assert_eq!(send().await.unwrap().status(), StatusCode::FORBIDDEN);
}
