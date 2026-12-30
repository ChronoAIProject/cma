use super::*;
use axum::body::{to_bytes, Body};
use axum::middleware::Next;
use layer1_public::AuthenticatedCaller;

pub(super) struct Fixture {
    pub provider: provider::Provider,
    pub app: Router,
    pub headers: HeaderMap,
    pub entered: Arc<AtomicUsize>,
    pub writes: Arc<AtomicUsize>,
}
impl Fixture {
    pub async fn new(entry: Entry, evidence: bool) -> Self {
        let provider = provider::Provider::new().await;
        let store = Arc::new(MemoryAuthStore::default());
        let mut auth = AuthState::with_store(
            crate::auth::http_projection::PROJECTION,
            AuthMode::Provider {
                base_url: provider.base.clone(),
                client_id: "fixture-client".into(),
                client_secret: "fixture-value".into(),
                public_url: "https://cma.example.test".into(),
            },
            None,
            store.clone(),
        )
        .with_agent_key_service(Some("fixture-service".into()))
        .with_resource_request_enabled(true)
        .with_create_refusal_evidence(evidence);
        let proxy = matches!(
            entry,
            Entry::ProxyOwner | Entry::ProxyRefresh | Entry::ProxyExpiredKeys | Entry::ProxyNoOwner
        );
        if proxy {
            auth = auth
                .with_identity_proxy(
                    true,
                    Some("https://identity.example.test".into()),
                    Some(format!("{}/jwks", provider.base)),
                    Some("https://cma.example.test".into()),
                )
                .unwrap();
        }
        *auth.fixture_metadata().write().await = Some(crate::auth::ProviderMetadata {
            authorization_endpoint: format!("{}/authorize", provider.base),
            token_endpoint: format!("{}/token", provider.base),
            userinfo_endpoint: Some(format!("{}/userinfo", provider.base)),
            introspection_endpoint: Some(format!("{}/introspect", provider.base)),
        });
        if matches!(
            entry,
            Entry::CookieFresh | Entry::CookieRefresh | Entry::ProxyOwner | Entry::ProxyRefresh
        ) {
            let expires = if matches!(entry, Entry::CookieRefresh | Entry::ProxyRefresh) {
                30
            } else {
                3600
            };
            store
                .put_subject(SubjectAuthState::new(
                    SubjectId::new("owner"),
                    Authorization::none(),
                    Profile::default(),
                    Some(DurableSubjectTokens {
                        access_token: SecretValue::new("retained-fixture".into()),
                        refresh_token: Some(SecretValue::new("renewal-fixture".into())),
                        expires_at: SystemTime::now() + Duration::from_secs(expires),
                    }),
                ))
                .await
                .unwrap();
        }
        let mut headers = HeaderMap::new();
        if proxy {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let claims = json!({"sub":"owner","iss":"https://identity.example.test","aud":"https://cma.example.test",
                "iat":now,"exp":now+60,"jti":"fixture-assertion","nyx_service_id":"fixture-service",
                "permissions":["cma:sandbox:use"]});
            let token = Signer::primary().token(&claims, "fixture-key");
            // Prime signing keys without touching renewable owner state.
            let mut warm_headers = HeaderMap::new();
            // Prime with an assertion for an owner having no retained credentials.
            let mut warm_claims = claims.clone();
            warm_claims["sub"] = json!("unretained-fixture");
            warm_headers.insert(
                crate::auth::nyxid_proxy::HEADER,
                Signer::primary()
                    .token(&warm_claims, "fixture-key")
                    .parse()
                    .unwrap(),
            );
            assert!(auth.resolve_request(&warm_headers).await.unwrap().is_some());
            headers.insert(crate::auth::nyxid_proxy::HEADER, token.parse().unwrap());
            if entry == Entry::ProxyExpiredKeys {
                advance_idle(Duration::from_secs(300)).await;
            }
        } else {
            match entry {
                Entry::CookieFresh | Entry::CookieRefresh => {
                    let login = auth
                        .issue_browser_login(SubjectId::new("owner"))
                        .await
                        .unwrap();
                    headers.insert(
                        header::COOKIE,
                        format!("cma_session={login}").parse().unwrap(),
                    );
                }
                Entry::ReadProof => {
                    headers.insert(
                        crate::auth::resource_request::HEADER,
                        "proof-fixture".parse().unwrap(),
                    );
                }
                _ => {
                    let token = if entry == Entry::AgentKey {
                        "nyxid_ag_fixture".into()
                    } else {
                        Signer::primary()
                            .token(&json!({"sub":"owner","token_type":"access"}), "fixture-key")
                    };
                    headers.insert(
                        header::AUTHORIZATION,
                        format!("Bearer {token}").parse().unwrap(),
                    );
                }
            }
        }
        let entered = Arc::new(AtomicUsize::new(0));
        let writes = Arc::new(AtomicUsize::new(0));
        async fn admitted(AuthenticatedCaller(caller): AuthenticatedCaller) -> StatusCode {
            assert_eq!(caller.subject, SubjectId::new("owner"));
            assert!(caller.authorization.allows(Capability::UseOwnSandboxes));
            StatusCode::OK
        }
        let boundary = {
            let (entered, writes) = (entered.clone(), writes.clone());
            move |request: Request<Body>, next: Next| {
                let (entered, writes) = (entered.clone(), writes.clone());
                async move {
                    entered.fetch_add(1, Ordering::SeqCst);
                    if request.method() != Method::GET {
                        if request.uri().path() == Kind::Input.path() {
                            assert_eq!(
                                request.headers()["idempotency-key"],
                                "original-fixture-input"
                            );
                        }
                        writes.fetch_add(1, Ordering::SeqCst);
                    }
                    next.run(request).await
                }
            }
        };
        let app = Router::new()
            .route(Kind::Read.path(), get(admitted))
            .route(Kind::Input.path(), post(admitted))
            .route(Kind::Create.path(), post(admitted))
            .layer(axum::middleware::from_fn(boundary))
            .layer(axum::middleware::from_fn_with_state(
                auth,
                crate::auth::attach_subject,
            ));
        Self {
            provider,
            app,
            headers,
            entered,
            writes,
        }
    }
    pub async fn request(&self, kind: Kind) -> (StatusCode, HeaderMap, Value) {
        let mut request = Request::builder()
            .method(kind.method())
            .uri(kind.path())
            .body(Body::empty())
            .unwrap();
        *request.headers_mut() = self.headers.clone();
        if kind == Kind::Input {
            request
                .headers_mut()
                .insert("idempotency-key", "original-fixture-input".parse().unwrap());
        }
        let response = self.app.clone().oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}
