//! Exercise the public review and refusal paths with an ordered owner and provider trace.
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::from_fn_with_state,
    response::Response,
    routing::{get, post},
    Extension, Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cma_auth::{
    auth::{
        attach_subject,
        keys::{KeyIssuer, KeyIssuerError},
        AuthMode, AuthState,
    },
    AccessHandle, ApiBearerCustody, AuthStore, BrowserLogin, DurableSubjectTokens, LoginAttempt,
    SecretDigest, SecretValue, SubjectAuthState,
};
use layer1_public::rest::personal_services::{ServiceReview, Target};
use layer2_core::{Authorization, ServiceId, StoreError, SubjectId};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tower::ServiceExt as _;

#[derive(Default)]
struct Trace {
    events: Mutex<Vec<&'static str>>,
    rows: Mutex<VecDeque<SubjectAuthState>>,
}

impl Trace {
    fn record(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl AuthStore for Trace {
    async fn access_mark(&self, _: &SubjectId) -> Result<Option<String>, StoreError> {
        self.record("mark");
        Ok(Some("fixture".into()))
    }
    async fn subject(&self, subject: &SubjectId) -> Result<Option<SubjectAuthState>, StoreError> {
        assert_eq!(subject.as_str(), "owner");
        self.record("owner");
        Ok(self.rows.lock().unwrap().pop_front())
    }
    async fn insert_api_bearer(&self, _: ApiBearerCustody) -> Result<bool, StoreError> {
        panic!("unexpected store operation")
    }

    async fn api_bearer(&self, _: &SecretDigest) -> Result<Option<ApiBearerCustody>, StoreError> {
        panic!("unexpected store operation")
    }

    async fn put_login_attempt(&self, _: LoginAttempt) -> Result<(), StoreError> {
        panic!("unexpected store operation")
    }

    async fn take_login_attempt(
        &self,
        _: &SecretDigest,
        _: &SecretDigest,
    ) -> Result<Option<LoginAttempt>, StoreError> {
        panic!("unexpected store operation")
    }

    async fn browser_login(&self, _: &SecretDigest) -> Result<Option<BrowserLogin>, StoreError> {
        panic!("unexpected store operation")
    }

    async fn browser_session(
        &self,
        _: &SecretDigest,
    ) -> Result<Option<(BrowserLogin, Option<SubjectAuthState>)>, StoreError> {
        panic!("unexpected store operation")
    }

    async fn delete_browser_login(&self, _: &SecretDigest) -> Result<(), StoreError> {
        panic!("unexpected store operation")
    }

    async fn insert_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        panic!("unexpected store operation")
    }

    async fn replace_unfenced_subject(&self, _: SubjectAuthState) -> Result<bool, StoreError> {
        panic!("unexpected store operation")
    }

    async fn replace_subject(
        &self,
        _: &str,
        _: u64,
        _: SubjectAuthState,
    ) -> Result<bool, StoreError> {
        panic!("unexpected store operation")
    }
}

#[async_trait::async_trait]
impl ServiceReview for Trace {
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        assert_eq!(owner.as_str(), "owner");
        assert!(matches!(target, Target::Create(request) if request.name == "demo"));
        self.record("names");
        Some(vec![ServiceId::new("repo")])
    }
    async fn refusal(&self, _: &SubjectId, _: Target<'_>) -> Option<Response> {
        panic!("a refused request cannot enter admission")
    }
}

fn provider(origin: &str, trace: Arc<Trace>) -> Router {
    let discovery = json!({
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
        "userinfo_endpoint": format!("{origin}/userinfo"),
        "introspection_endpoint": format!("{origin}/introspect"),
    });
    Router::new()
        .route("/.well-known/openid-configuration", get(move || async move { Json(discovery) }))
        .route("/introspect", post(|| async {
            Json(json!({"sub":"owner","active":true,"jti":"fixture-agent","scope":"proxy",
                "aud":"service","token_type":"api_key","permissions":["cma:sandbox:use"]}))
        }))
        .route("/oauth/bindings", post(|Extension(log): Extension<Arc<Trace>>, Json(body): Json<Value>| async move {
            if body == json!({}) {
                log.record("probe");
                return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid_request"})));
            }
            log.record("binding");
            (StatusCode::FORBIDDEN, Json(json!({"error":"person_required",
                "consent_url":"https://issuer.example.test/agree?app=client"})))
        }))
        .route("/api/v1/user-services", get(|Extension(log): Extension<Arc<Trace>>| async move {
            log.record("connections");
            Json(json!([{"id":"id","slug":"mine","is_active":true,"credential_source":{"type":"personal"},
                "catalog_service_id":"official","catalog_service_slug":"repo"}]))
        }))
        .route("/api/v1/services", get(|Extension(log): Extension<Arc<Trace>>| async move {
            log.record("catalog");
            Json(json!([{"id":"official","slug":"repo","is_active":true}]))
        }))
        .layer(Extension(trace))
}

fn owner_row() -> (SubjectAuthState, SecretValue) {
    let claims = json!({"allow_all_services":false,"allowed_service_ids":[]});
    let token = SecretValue::new(format!(
        "e30.{}.fixture",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    ));
    let mut row = SubjectAuthState::new(
        SubjectId::new("owner"),
        Authorization::none(),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: token.clone(),
            refresh_token: None,
            expires_at: SystemTime::now() + Duration::from_secs(300),
        }),
    );
    row.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("fixture".into()),
        signing_key: SecretValue::new("unused".into()),
    });
    (row, token)
}

async fn review(auth: &AuthState, issuer: &KeyIssuer, log: &Trace) {
    let repo = [ServiceId::new("repo")];
    let absent = [ServiceId::new("absent"), ServiceId::new("repo")];
    assert!(!issuer.resolves_all("fixture", &absent).await.unwrap());
    assert_eq!(log.take(), ["connections"]);
    assert!(issuer.resolves_all("fixture", &repo).await.unwrap());
    assert_eq!(log.take(), ["connections", "catalog"]);

    let (row, token) = owner_row();
    let owner = &row.subject;
    let mut crossed = row.clone();
    crossed.subject = SubjectId::new("other");
    let mut invalid = row.clone();
    invalid.revision = 0;
    for bad in [crossed, invalid] {
        log.rows.lock().unwrap().push_back(bad);
        assert_eq!(
            auth.review_handle_services(owner, issuer, &repo)
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(log.take(), ["owner"]);
    }

    log.rows
        .lock()
        .unwrap()
        .extend([row.clone(), row.clone(), row.clone()]);
    let wrong = SecretValue::new("other".into());
    assert!(matches!(
        auth.missing_key_services(owner, issuer, &wrong, &repo)
            .await,
        Err(KeyIssuerError::Unavailable(_))
    ));
    assert_eq!(log.take(), ["owner"]);
    let (names, _) = auth
        .missing_key_services(owner, issuer, &token, &repo)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(names, ["repo"]);
    assert_eq!(log.take(), ["owner", "connections", "catalog"]);
    assert!(auth
        .review_handle_services(owner, issuer, &absent)
        .await
        .is_none());
    assert_eq!(log.take(), ["owner", "connections"]);

    // A concurrent winner supplies the renewal without fetching another listing.
    let mut newer = row.clone();
    newer.revision += 1;
    newer.token_generation += 1;
    log.rows.lock().unwrap().extend([row.clone(), newer]);
    let refusal = auth
        .review_handle_services(owner, issuer, &repo)
        .await
        .unwrap();
    assert_eq!(refusal.status(), StatusCode::CONFLICT);
    assert_eq!(log.take(), ["owner", "connections", "catalog", "owner"]);
}

async fn guidance(auth: Arc<AuthState>, log: Arc<Trace>) {
    let reader: Arc<dyn ServiceReview> = log.clone();
    let app = Router::new()
        .route("/api/v1/agents", post(|| async { StatusCode::ACCEPTED }))
        .layer(from_fn_with_state(auth, attach_subject))
        .layer(Extension(reader));
    let response = app
        .oneshot(
            Request::post("/api/v1/agents")
                .header(header::AUTHORIZATION, "Bearer nyxid_ag_fixture-one")
                .header("idempotency-key", "fixture")
                .body(Body::from(r#"{"name":"demo"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "person_required");
    assert_eq!(
        body["consent_url"],
        "https://issuer.example.test/agree?app=client&service=repo"
    );
    assert_eq!(log.take(), ["owner", "mark", "binding", "owner", "names"]);
}

#[test]
fn consent_reads_follow_owner_and_provider_decisions() {
    const CHILD: &str = "CMA_CONSENT_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        // Keep transport overrides and proxy settings outside the loopback fixture.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "access_consent::io::consent_reads_follow_owner_and_provider_decisions",
            ])
            .env_clear()
            .env(CHILD, "1")
            .env("RUST_MIN_STACK", "33554432")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let log = Arc::new(Trace::default());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let app = provider(&origin, log.clone());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let auth = AuthState::with_store_and_nyxid_public_url(
                crate::http_projection::PROJECTION,
                AuthMode::Provider {
                    base_url: origin.clone(),
                    client_id: "client".into(),
                    client_secret: "fixture".into(),
                    public_url: "https://client.example.test".into(),
                },
                None,
                log.clone(),
                Some("https://issuer.example.test".into()),
            )
            .with_agent_key_service(Some("service".into()));
            let issuer = KeyIssuer::new(reqwest::Client::new(), origin, "fixture");
            auth.probe_key_access().await;
            assert!(auth.key_access_offered());
            assert_eq!(log.take(), ["probe"]);
            review(&auth, &issuer, &log).await;
            guidance(auth, log).await;
            server.abort();
        });
}
