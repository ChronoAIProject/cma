use super::*;
use crate::auth::{nyxid_proxy::jwt::Signer, ProviderMetadata};
use futures_util::{stream, StreamExt};
use serde_json::json;
use std::convert::Infallible;
use tokio::sync::{RwLock, Semaphore};

pub(super) struct Endpoint {
    pub(super) reply: RwLock<Reply>,
    pub(super) calls: AtomicUsize,
    pub(super) chunks: AtomicUsize,
    pub(super) release: Semaphore,
    pub(super) completed: Semaphore,
}

struct Completion(Arc<Endpoint>);

impl Drop for Completion {
    fn drop(&mut self) {
        self.0.completed.add_permits(1);
    }
}

impl Endpoint {
    fn new(reply: Reply) -> Arc<Self> {
        Arc::new(Self {
            reply: RwLock::new(reply),
            calls: AtomicUsize::new(0),
            chunks: AtomicUsize::new(0),
            release: Semaphore::new(0),
            completed: Semaphore::new(0),
        })
    }

    async fn respond(self: Arc<Self>, body: Value) -> Response {
        let _completion = Completion(self.clone());
        self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = *self.reply.read().await;
        match reply {
            Reply::Delayed(delay) => tokio::time::sleep(delay).await,
            Reply::HeadersHeld => self.release.acquire().await.unwrap().forget(),
            _ => {}
        }
        let body = match reply {
            Reply::BodyHeld | Reply::Trickle => {
                let prefix = self.clone();
                Body::from_stream(
                    stream::once(async move {
                        prefix.chunks.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, Infallible>("{".to_owned())
                    })
                    .chain(stream::unfold(
                        self.clone(),
                        move |endpoint| async move {
                            match reply {
                                Reply::Trickle => {
                                    tokio::time::sleep(Duration::from_millis(100)).await
                                }
                                _ => endpoint.release.acquire().await.unwrap().forget(),
                            }
                            endpoint.chunks.fetch_add(1, Ordering::SeqCst);
                            Some((Ok::<_, Infallible>(" ".to_owned()), endpoint))
                        },
                    )),
                )
            }
            _ => Body::from(body.to_string()),
        };
        ([(header::CONTENT_TYPE, "application/json")], body).into_response()
    }
}

pub(super) struct Fixture {
    pub(super) auth: Arc<AuthState>,
    pub(super) store: Arc<MemoryAuthStore>,
    pub(super) endpoint: Arc<Endpoint>,
    pub(super) discovery: Arc<Endpoint>,
    pub(super) entered: Arc<AtomicUsize>,
    pub(super) verifier: Verifier,
    pub(super) token: String,
    initial: SubjectAuthState,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    pub(super) async fn new(
        operation: Operation,
        reply: Reply,
        cold_delay: Option<Duration>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let endpoint = Endpoint::new(reply);
        let discovery = Endpoint::new(Reply::Delayed(cold_delay.unwrap_or_default()));
        let metadata = ProviderMetadata {
            authorization_endpoint: format!("{base}/authorize"),
            token_endpoint: format!("{base}/dependency"),
            userinfo_endpoint: None,
            introspection_endpoint: Some(format!("{base}/dependency")),
        };
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let claims = json!({
            "iss": "https://issuer.example.test", "aud": "fixture-audience",
            "nyx_service_id": "fixture-service", "sub": "fixture-owner",
            "iat": now, "exp": now + 60, "jti": "fixture-assertion", "permissions": [],
        });
        let body = match operation {
            Operation::Exchange => json!({
                "access_token": "fixture-new-access", "refresh_token": "fixture-new-refresh",
                "expires_in": 3600,
            }),
            Operation::Proof => json!({
                "active": true, "token_type": "resource_request", "aud": "fixture-service",
                "sub": "fixture-owner", "scope": "proxy", "iss": "https://issuer.example.test",
                "iat": now, "exp": now + 60, "jti": uuid::Uuid::new_v4().to_string(),
                "permissions": [], "independent_commands": false,
                "resource_request": descriptor::Descriptor::from_request(
                    &axum::http::Method::GET, &READ.parse().unwrap(), &Default::default()
                ).unwrap(),
            }),
            Operation::Jwks => json!({"keys": [Signer::primary().key("fixture-key")]}),
        };
        let app = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get({
                    let endpoint = discovery.clone();
                    let body = json!({
                        "authorization_endpoint": metadata.authorization_endpoint,
                        "token_endpoint": metadata.token_endpoint,
                        "introspection_endpoint": metadata.introspection_endpoint,
                    });
                    move || endpoint.clone().respond(body.clone())
                }),
            )
            .route(
                "/dependency",
                get({
                    let endpoint = endpoint.clone();
                    let body = body.clone();
                    move || endpoint.clone().respond(body.clone())
                })
                .post({
                    let endpoint = endpoint.clone();
                    move || endpoint.clone().respond(body.clone())
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let store = Arc::new(MemoryAuthStore::default());
        let initial = SubjectAuthState::new(
            SubjectId::new("fixture-owner"),
            Authorization::none(),
            Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("fixture-old-access".into()),
                refresh_token: Some(SecretValue::new("fixture-old-refresh".into())),
                expires_at: SystemTime::UNIX_EPOCH,
            }),
        );
        store.insert_subject(initial.clone()).await.unwrap();
        let auth = AuthState::with_store(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: base.clone(),
                client_id: "fixture-client".into(),
                client_secret: "fixture-secret".into(),
                public_url: "https://cma.example.test".into(),
            },
            None,
            store.clone(),
        )
        .with_agent_key_service(Some("fixture-service".into()))
        .with_resource_request_enabled(true);
        if cold_delay.is_none() {
            *auth.metadata.write().await = Some(metadata);
        }
        let verifier = Verifier::new(Config {
            issuer: "https://issuer.example.test".into(),
            audience: "fixture-audience".into(),
            service_id: "fixture-service".into(),
            jwks_url: format!("{base}/dependency"),
        })
        .unwrap();
        Self {
            auth,
            store,
            endpoint,
            discovery,
            verifier,
            initial,
            server,
            entered: Arc::new(AtomicUsize::new(0)),
            token: Signer::primary().token(&claims, "fixture-key"),
        }
    }

    pub(super) async fn run(&self, operation: Operation) -> bool {
        match operation {
            Operation::Exchange => {
                let mut state = self
                    .store
                    .subject(&self.initial.subject)
                    .await
                    .unwrap()
                    .unwrap();
                match refresh::refresh_if_needed(&self.auth, &mut state).await {
                    Ok(()) => true,
                    Err(error @ StoreError::Unavailable(_)) => {
                        assert_eq!(error, crate::auth::identity_retry::unavailable());
                        false
                    }
                    Err(error) => panic!("unexpected exchange failure: {error:?}"),
                }
            }
            Operation::Proof => {
                let entered = self.entered.clone();
                let app = Router::new()
                    .route(
                        READ,
                        get(move || {
                            entered.fetch_add(1, Ordering::SeqCst);
                            async { StatusCode::OK }
                        }),
                    )
                    .layer(axum::middleware::from_fn_with_state(
                        self.auth.clone(),
                        crate::auth::middleware::attach_subject,
                    ));
                let response = app
                    .oneshot(
                        HttpRequest::get(READ)
                            .header(HEADER, "fixture-proof")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                if response.status() == StatusCode::OK {
                    return true;
                }
                assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(response.headers()[header::RETRY_AFTER], "3");
                let body = to_bytes(response.into_body(), 4096).await.unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["retryable"], true);
                assert_eq!(body["code"], "resource_request_unavailable");
                false
            }
            Operation::Jwks => match self.verifier.verify(&self.token).await {
                Ok(identity) => {
                    assert_eq!(identity.subject, "fixture-owner");
                    true
                }
                Err(VerifyError::Retryable { cause, retry_after }) => {
                    assert!(matches!(
                        cause,
                        TransportCause::Timeout | TransportCause::BodyTimeout
                    ));
                    assert!(!retry_after.remaining().is_zero());
                    false
                }
                Err(error) => panic!("unexpected JWKS failure: {error:?}"),
            },
        }
    }

    pub(super) async fn assert_custody(&self) -> SubjectAuthState {
        let current = self
            .store
            .subject(&self.initial.subject)
            .await
            .unwrap()
            .unwrap();
        assert!(
            current.refresh_lease.is_none(),
            "timeout must abandon the refresh lease"
        );
        assert_eq!(current.tokens, self.initial.tokens);
        assert_eq!(current.token_generation, self.initial.token_generation);
        assert_eq!(current.incarnation, self.initial.incarnation);
        assert_eq!(current.authorization, self.initial.authorization);
        current
    }
}
