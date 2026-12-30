use super::*;
use crate::connections::{router, ConsentCaller};
use axum::{
    body::{to_bytes, Body},
    http::{request::Parts, Request},
    middleware,
    routing::get,
    Form,
};
use cma_auth::auth::{
    attach_subject,
    persistence::{DurableSubjectTokens, MemoryAuthStore, SecretValue, SubjectAuthState},
    AuthMode, ProviderMetadata,
};
use layer1_public::AuthenticatedCaller;
use serde_json::{json, Value};
use tower::ServiceExt;

struct VerifiedCaller(Caller);

impl<S: Send + Sync> FromRequestParts<S> for VerifiedCaller {
    type Rejection = <AuthenticatedCaller as FromRequestParts<S>>::Rejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthenticatedCaller(caller) =
            AuthenticatedCaller::from_request_parts(parts, state).await?;
        Ok(Self(caller))
    }
}

impl From<VerifiedCaller> for Caller {
    fn from(value: VerifiedCaller) -> Self {
        value.0
    }
}

impl From<VerifiedCaller> for ConsentCaller {
    fn from(value: VerifiedCaller) -> Self {
        Self {
            caller: value.0,
            credential_source: CredentialSource::Retained,
            session_owner: None,
            credential: None,
        }
    }
}

async fn auth() -> (Arc<AuthState>, String, tokio::task::JoinHandle<()>) {
    let provider = Router::new()
        .route(
            "/userinfo",
            get(|| async { Json(json!({"sub":"owner","permissions":["cma:sandbox:use"]})) }),
        )
        .route(
            "/introspect",
            post(
                |Form(fields): Form<std::collections::HashMap<String, String>>| async move {
                    let mut claims =
                        json!({"active":true,"sub":"owner","permissions":["cma:sandbox:use"]});
                    if fields["token_type_hint"] == "api_key" {
                        let label = fields["token"].strip_prefix("nyxid_ag_").unwrap();
                        claims["token_type"] = json!("api_key");
                        claims["aud"] = json!(if label == "wrong-service" {
                            "other"
                        } else {
                            "fixture"
                        });
                        claims["scope"] = json!("proxy");
                        if label != "unknown" {
                            claims["jti"] = json!(label);
                        }
                        if label == "foreign" {
                            claims["sub"] = json!("foreign");
                        }
                        if label == "expired" {
                            claims["exp"] = json!(1);
                        }
                    }
                    Json(claims)
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let store = Arc::new(MemoryAuthStore::default());
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: base.clone(),
            client_id: "fixture".into(),
            client_secret: uuid::Uuid::new_v4().to_string(),
            public_url: "https://cma.example".into(),
        },
        None,
        store.clone(),
    )
    .with_agent_key_service(Some("fixture".into()));
    *auth.fixture_metadata().write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/token"),
        introspection_endpoint: Some(format!("{base}/introspect")),
        userinfo_endpoint: Some(format!("{base}/userinfo")),
    });
    let owner = SubjectId::new("owner");
    store
        .put_subject(SubjectAuthState::new(
            owner.clone(),
            Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new(uuid::Uuid::new_v4().to_string()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        ))
        .await
        .unwrap();
    let cookie = auth.issue_browser_login(owner).await.unwrap();
    (auth, cookie, task)
}

#[tokio::test]
async fn subscription_sign_in_caller_table() {
    let (auth, cookie, task) = auth().await;
    for (label, expected) in [
        ("browser", 200),
        ("bearer", 200),
        ("external", 200),
        ("sandbox", 403),
        ("unknown", 403),
        ("foreign", 404),
        ("wrong-service", 401),
        ("expired", 401),
    ] {
        let (service, broker, store, _) = fixture();
        let intent = uuid::Uuid::new_v4().to_string();
        store.0.lock().unwrap().pending.as_mut().unwrap().intent = intent.clone();
        let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = actions.clone();
        let app = router::<VerifiedCaller, VerifiedCaller>(Arc::new(service), auth.clone())
            .layer(middleware::map_response(
                move |response: axum::response::Response| {
                    let captured = captured.clone();
                    async move {
                        if let Some(action) = response.extensions().get::<SubscriptionDecision>() {
                            captured.lock().unwrap().push(*action);
                        }
                        response
                    }
                },
            ))
            .layer(middleware::from_fn_with_state(auth.clone(), attach_subject));
        let target = json!({"type":"agent","id":"unrelated"});
        let active = json!({"service_id":CODEX_SUBSCRIPTION_CONNECTION,"intent_id":intent});
        let start =
            json!({"target":target,"service_id":CODEX_SUBSCRIPTION_CONNECTION,"intent_id":intent});
        let mut reconnect = start.clone();
        reconnect["force"] = json!(true);
        let observe = json!({"target":target,"active":active});
        let token = match label {
            "bearer" => uuid::Uuid::new_v4().to_string(),
            _ => format!("nyxid_ag_{label}"),
        };
        for (path, body) in [
            ("start", start.clone()),
            ("start", start),
            ("start", reconnect),
            ("check", observe.clone()),
            ("cancel", observe),
        ] {
            let mut req = Request::post(format!("/auth/connections/{path}"))
                .header(header::CONTENT_TYPE, "application/json");
            req = if label == "browser" {
                req.header(header::COOKIE, format!("cma_session={cookie}"))
            } else {
                req.header(header::AUTHORIZATION, format!("Bearer {token}"))
            };
            let response = app
                .clone()
                .oneshot(req.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
            let result: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            let want = if path == "check" && expected == 403 {
                200
            } else {
                expected
            };
            assert_eq!(status, want, "{label} {path}");
            if want == 403 {
                assert_eq!(
                    result["code"],
                    "subscription_sign_in_requires_external_caller"
                );
                assert!(result["detail"].as_str().unwrap().contains("browser"));
            }
            if path == "start" && want == 200 {
                assert!(result["hosted_url"].is_string());
                assert!(result["user_code"].is_string());
            } else {
                assert!(result.get("user_code").is_none() && result.get("hosted_url").is_none());
            }
        }
        use SubscriptionDecision::{Cancel, Reconnect, Start};
        let actions = actions.lock().unwrap();
        if expected == 200 {
            assert!(matches!(
                actions.as_slice(),
                [Start, Start, Reconnect, Cancel]
            ));
        } else {
            assert!(actions.is_empty());
        }
        assert_eq!(
            broker.starts.load(Ordering::SeqCst),
            if expected == 200 { 3 } else { 0 }
        );
        assert_eq!(
            store.0.lock().unwrap().pending.as_ref().unwrap().state,
            if expected == 200 {
                BrokerHandoffState::Cancelled
            } else {
                BrokerHandoffState::Pending
            }
        );
    }
    task.abort();
}
