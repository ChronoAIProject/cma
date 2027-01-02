use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::from_fn_with_state,
    routing::{get, post},
    Extension, Form, Json, Router,
};
use base64::Engine as _;
use cma_auth::{
    auth::{attach_subject, AuthMode, AuthState, VerifiedAuditWriter},
    ApiBearerCustody, AuthStore, BrowserLogin, LoginAttempt, SecretDigest, SubjectAuthState,
};
use layer1_public::{rest::worker_credentials::VerifiedGatewayService, AuthenticatedSubject};
use layer2_core::{StoreError, SubjectId};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt as _;

const AUDIT_PATH: &str = "/api/v1/cmaeg/request-audit";
const CLASSIFIER_PATH: &str = "/api/v1/cmaeg/worker-credentials/classify";
const WRITE: &str = "cma:gateway:audit:write";
const BINDINGS: &str = "cma:provider:bindings";
const RECORDS: &str = "cma:gateway:records";
const SUBJECT: &str = "fixture-audit-writer";

// The machine service boundary must never resolve browser or owner custody.
struct UnusedAuthStore;

#[async_trait::async_trait]
impl AuthStore for UnusedAuthStore {
    async fn insert_api_bearer(&self, _: ApiBearerCustody) -> Result<bool, StoreError> {
        unreachable!()
    }

    async fn api_bearer(&self, _: &SecretDigest) -> Result<Option<ApiBearerCustody>, StoreError> {
        unreachable!()
    }

    async fn put_login_attempt(&self, _: LoginAttempt) -> Result<(), StoreError> {
        unreachable!()
    }

    async fn take_login_attempt(
        &self,
        _: &SecretDigest,
        _: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        unreachable!()
    }

    async fn browser_login(&self, _: &SecretDigest) -> Result<Option<BrowserLogin>, StoreError> {
        unreachable!()
    }

    async fn browser_session(
        &self,
        _: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        unreachable!()
    }

    async fn delete_browser_login(&self, _: &SecretDigest) -> Result<(), StoreError> {
        unreachable!()
    }

    async fn insert_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        unreachable!()
    }

    async fn replace_unfenced_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        unreachable!()
    }

    async fn replace_subject(
        &self,
        _: &str,
        _: u64,
        _: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        unreachable!()
    }

    async fn subject(&self, _: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError> {
        unreachable!()
    }
}

#[test]
fn audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities() {
    const FIXTURE: &str = "CMA_AUTH_AUDIT_WRITER_FIXTURE";
    if std::env::var_os(FIXTURE).is_some() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(check_audit_writer());
        return;
    }

    // Keep provider transport and client proxy settings local to the fixture.
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities",
        ])
        .env_clear()
        .env("RUST_MIN_STACK", "33554432")
        .env(FIXTURE, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&result.stderr),
    );
}

async fn check_audit_writer() {
    let payload = json!({"sub": SUBJECT, "sa": true, "token_type": "access"});
    let token = format!(
        "e30.{}.fixture",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string())
    );
    let bearer = format!("Bearer {token}");
    let userinfo_bearer = bearer.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let discovery = json!({
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "userinfo_endpoint": format!("{origin}/userinfo"),
        "introspection_endpoint": format!("{origin}/introspect"),
    });
    let permissions = Arc::new(Mutex::new(Vec::<&str>::new()));
    let response_permissions = permissions.clone();
    let provider = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || {
                let discovery = discovery.clone();
                async move { Json(discovery) }
            }),
        )
        .route(
            "/userinfo",
            get(move |headers: axum::http::HeaderMap| {
                assert_eq!(headers[header::AUTHORIZATION], userinfo_bearer.as_str());
                async { Json(json!({"sub": SUBJECT})) }
            }),
        )
        .route(
            "/introspect",
            post(move |Form(form): Form<BTreeMap<String, String>>| {
                assert_eq!(form["token"], token);
                assert_eq!(form["token_type_hint"], "access_token");
                let permissions = response_permissions.lock().unwrap().clone();
                async move {
                    let expires_at = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 300;
                    Json(json!({
                        "active": true,
                        "sub": SUBJECT,
                        "token_type": "access",
                        "exp": expires_at,
                        "permissions": permissions,
                    }))
                }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let auth = AuthState::with_store_and_nyxid_public_url(
        super::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: origin.clone(),
            client_id: "fixture-client".into(),
            client_secret: "synthetic".into(),
            public_url: "https://client.example.test".into(),
        },
        None,
        Arc::new(UnusedAuthStore),
        Some(origin),
    );
    let app = Router::new()
        .route(
            AUDIT_PATH,
            post(
                |Extension(AuthenticatedSubject(subject)): Extension<AuthenticatedSubject>,
                 Extension(writer): Extension<VerifiedAuditWriter>,
                 classifier: Option<Extension<VerifiedGatewayService>>| async move {
                    assert_eq!(subject.as_str(), SUBJECT);
                    assert_eq!(writer.subject().as_str(), SUBJECT);
                    assert!(classifier.is_none());
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .route(
            CLASSIFIER_PATH,
            post(
                |_: Extension<VerifiedGatewayService>,
                 writer: Option<Extension<VerifiedAuditWriter>>| async move {
                    assert!(writer.is_none());
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .layer(from_fn_with_state(auth, attach_subject));

    let missing = app
        .clone()
        .oneshot(Request::post(AUDIT_PATH).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(missing.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        missing.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let refusal: Value =
        serde_json::from_slice(&to_bytes(missing.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(refusal["code"], "worker_classifier_auth_required");
    assert_eq!(
        refusal["detail"],
        "Gateway machine service authentication is required."
    );
    for (route, grants, expected) in [
        (
            AUDIT_PATH,
            &[BINDINGS, RECORDS, WRITE][..],
            StatusCode::NO_CONTENT,
        ),
        (
            AUDIT_PATH,
            &[RECORDS, WRITE, BINDINGS][..],
            StatusCode::NO_CONTENT,
        ),
        (
            AUDIT_PATH,
            &[WRITE, RECORDS, BINDINGS][..],
            StatusCode::NO_CONTENT,
        ),
        (AUDIT_PATH, &["cma:*", WRITE][..], StatusCode::NO_CONTENT),
        (AUDIT_PATH, &["*", WRITE][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &[BINDINGS, RECORDS][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &[BINDINGS, WRITE][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &[RECORDS, WRITE][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &[WRITE][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &[][..], StatusCode::FORBIDDEN),
        (AUDIT_PATH, &["cma:*"][..], StatusCode::FORBIDDEN),
        (
            AUDIT_PATH,
            &[BINDINGS, RECORDS, "cma:gateway:audit:write "][..],
            StatusCode::FORBIDDEN,
        ),
        (
            AUDIT_PATH,
            &[BINDINGS, RECORDS, " cma:gateway:audit:write"][..],
            StatusCode::FORBIDDEN,
        ),
        (
            AUDIT_PATH,
            &[BINDINGS, RECORDS, "cma:gateway:audit:Write"][..],
            StatusCode::FORBIDDEN,
        ),
        (
            CLASSIFIER_PATH,
            &[BINDINGS, RECORDS][..],
            StatusCode::NO_CONTENT,
        ),
        (
            CLASSIFIER_PATH,
            &[BINDINGS, WRITE][..],
            StatusCode::FORBIDDEN,
        ),
    ] {
        *permissions.lock().unwrap() = grants.to_vec();
        let response = app
            .clone()
            .oneshot(
                Request::post(route)
                    .header(header::AUTHORIZATION, bearer.as_str())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{route} with {grants:?}");
        if expected == StatusCode::FORBIDDEN {
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let refusal: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap())
                    .unwrap();
            assert_eq!(refusal["code"], "worker_classifier_forbidden");
            assert_eq!(
                refusal["detail"],
                "Current Gateway machine service authority is required."
            );
        }
    }
    server.abort();
}

#[tokio::test]
async fn unsupported_publication_refuses_before_any_subject_io() {
    let owner = SubjectId::new("owner");
    let row = SubjectAuthState::new(
        owner.clone(),
        layer2_core::Authorization::none(),
        Default::default(),
        None,
    );
    assert!(matches!(UnusedAuthStore.access_mark(&owner).await,
        Err(StoreError::Unavailable(detail)) if detail == "access admission unavailable"));
    assert!(!UnusedAuthStore
        .publish_fetched_access("mark", cma_auth::SignInSubject::Absent, row)
        .await
        .unwrap());
}
