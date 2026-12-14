//! Legacy identity propagation must never become either authentication or a refusal.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const LEGACY_HEADER: &str = "x-nyxid-identity-token";

async fn inspect_ambient(auth: layer1_public::AuthenticatedResourceCaller) -> Json<Value> {
    assert!(matches!(
        auth.context.credential_source,
        CredentialSource::Independent { .. }
    ));
    assert!(auth.credential.is_some());
    Json(json!({"subject": auth.context.caller.subject.as_str()}))
}

struct IdentityFixture {
    base: String,
    bearer: String,
    api_key: String,
    userinfo_calls: Arc<AtomicUsize>,
    forms: Arc<RwLock<Vec<HashMap<String, String>>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for IdentityFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl IdentityFixture {
    async fn new() -> Self {
        let userinfo_calls = Arc::new(AtomicUsize::new(0));
        let seen_userinfo = userinfo_calls.clone();
        let forms = Arc::new(RwLock::new(Vec::<HashMap<String, String>>::new()));
        let seen_forms = forms.clone();
        let bearer = uuid::Uuid::new_v4().to_string();
        let key = format!("nyx_{}", uuid::Uuid::new_v4().simple());
        let expected_bearer = bearer.clone();
        let expiry = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3600;
        let provider = Router::new()
            .route(
                "/userinfo",
                get(move |headers: HeaderMap| {
                    let seen = seen_userinfo.clone();
                    let expected = expected_bearer.clone();
                    async move {
                        assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {expected}"));
                        seen.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"sub": "owner"}))
                    }
                }),
            )
            .route(
                "/introspect",
                post(move |Form(form): Form<HashMap<String, String>>| {
                    let seen = seen_forms.clone();
                    async move {
                        let hint = form["token_type_hint"].clone();
                        seen.write().await.push(form);
                        Json(match hint.as_str() {
                            "access_token" => json!({
                                "active": true, "sub": "owner", "token_type": "access",
                                "exp": expiry, "permissions": ["cma:sandbox:use"]
                            }),
                            "api_key" => json!({
                                "active": true, "sub": "owner", "token_type": "api_key",
                                "aud": "cma-service", "scope": "proxy",
                                "permissions": ["cma:sandbox:use"]
                            }),
                            "resource_request" => json!({"active": false}),
                            _ => panic!("unexpected introspection type"),
                        })
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        Self {
            base,
            bearer,
            api_key: key,
            userinfo_calls,
            forms,
            server,
        }
    }

    async fn auth(&self, enabled: bool) -> Arc<AuthState> {
        let store = Arc::new(MemoryAuthStore::default());
        store.set_unavailable(true);
        let auth = AuthState::with_store(
            AuthMode::Provider {
                base_url: self.base.clone(),
                client_id: "cma-client".into(),
                client_secret: uuid::Uuid::new_v4().to_string(),
                public_url: "https://cma.example".into(),
            },
            None,
            store,
        )
        .with_agent_key_service(Some("cma-service".into()))
        .with_resource_request_enabled(enabled);
        *auth.fixture_metadata().write().await = Some(ProviderMetadata {
            authorization_endpoint: format!("{}/authorize", self.base),
            token_endpoint: format!("{}/token", self.base),
            introspection_endpoint: Some(format!("{}/introspect", self.base)),
            userinfo_endpoint: Some(format!("{}/userinfo", self.base)),
        });
        auth
    }
}

#[tokio::test]
async fn legacy_identity_header_preserves_independently_verified_bearers_and_keys() {
    let fixture = IdentityFixture::new().await;
    let bearer = &fixture.bearer;
    let key = &fixture.api_key;
    let userinfo_calls = &fixture.userinfo_calls;
    let forms = &fixture.forms;
    for enabled in [false, true] {
        let auth = fixture.auth(enabled).await;
        let app = Router::new()
            .route("/api/v1/agents", get(inspect_ambient))
            .layer(axum::middleware::from_fn_with_state(
                auth,
                crate::auth::attach_subject,
            ));
        for credential in [&bearer, &key] {
            let read = HttpRequest::get("/api/v1/agents")
                .header(header::AUTHORIZATION, format!("Bearer {credential}"))
                .header(LEGACY_HEADER, "untrusted-legacy-identity-assertion")
                .body(Body::empty())
                .unwrap();
            let response = app.clone().oneshot(read).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"subject":"owner"})
            );
        }
        let legacy_only = HttpRequest::get("/api/v1/agents")
            .header(LEGACY_HEADER, "untrusted-legacy-identity-assertion")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(legacy_only).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let before_userinfo = userinfo_calls.load(Ordering::SeqCst);
        let before_forms = forms.read().await.len();
        for proof in ["", "malformed-explicit-proof"] {
            let explicit = HttpRequest::get("/api/v1/agents")
                .header(header::AUTHORIZATION, format!("Bearer {bearer}"))
                .header(LEGACY_HEADER, "untrusted-legacy-identity-assertion")
                .header(HEADER, proof)
                .body(Body::empty())
                .unwrap();
            assert_eq!(
                app.clone().oneshot(explicit).await.unwrap().status(),
                if enabled {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::FORBIDDEN
                }
            );
        }
        assert_eq!(userinfo_calls.load(Ordering::SeqCst), before_userinfo);
        let forms = forms.read().await;
        assert_eq!(forms.len(), before_forms + usize::from(enabled));
        assert!(forms[before_forms..]
            .iter()
            .all(|form| form["token_type_hint"] == "resource_request"));
    }
    assert_eq!(userinfo_calls.load(Ordering::SeqCst), 0);
    for (hint, credential) in [("access_token", &bearer), ("api_key", &key)] {
        assert_eq!(
            forms
                .read()
                .await
                .iter()
                .filter(|form| form["token_type_hint"] == hint && &form["token"] == credential)
                .count(),
            2
        );
    }
}

#[derive(Default)]
struct RecordingStandingReader(std::sync::Mutex<Vec<(layer2_core::SubjectId, Option<u64>)>>);

#[async_trait::async_trait]
impl layer1_public::rest::sandbox_standing::StandingReader for RecordingStandingReader {
    async fn read(
        &self,
        owner: &layer2_core::SubjectId,
        minimum: Option<u64>,
    ) -> Result<Option<Value>, layer1_public::rest::sandbox_standing::StandingUnavailable> {
        self.0.lock().unwrap().push((owner.clone(), minimum));
        Ok(Some(json!({"standing_revision": "42"})))
    }
}

#[tokio::test]
async fn mounted_standing_accepts_personal_authority_and_refuses_same_subject_api_key() {
    let fixture = IdentityFixture::new().await;
    let standing = Arc::new(RecordingStandingReader::default());
    let app = layer1_public::rest::sandbox_standing::router(Some(standing.clone())).layer(
        axum::middleware::from_fn_with_state(
            fixture.auth(false).await,
            crate::auth::attach_subject,
        ),
    );
    for (credential, status) in [
        (&fixture.bearer, StatusCode::OK),
        (&fixture.api_key, StatusCode::FORBIDDEN),
    ] {
        let request = HttpRequest::get("/api/v1/account/sandbox-standing?min_standing_revision=41")
            .header(header::AUTHORIZATION, format!("Bearer {credential}"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert!(!response.headers().contains_key(header::ETAG));
        if status == StatusCode::OK {
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"enabled": true, "standing": {"standing_revision": "42"}})
            );
        }
    }
    assert_eq!(
        *standing.0.lock().unwrap(),
        [(layer2_core::SubjectId::new("owner"), Some(41))]
    );
}
