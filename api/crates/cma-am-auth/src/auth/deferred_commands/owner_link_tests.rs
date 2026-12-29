//! Actual key middleware and grant reader against a synthetic identity provider.
use super::test_fixture::{DeferredFixture, Gate, Reply, INITIAL};
use crate::auth::{self, service_authorization as grants};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Request, StatusCode},
    middleware,
    routing::get,
    Json, Router,
};
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    SubjectId,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::RwLock;
use tower::ServiceExt as _;

const GRANT: &str = "/auth/service-authorization";
const DOMAIN: &str = "https://identity.example.test";
const MANAGEMENT: &str = "https://identity.example.test/settings/consents";
const DRIVE: &str = "00000000-0000-4000-8000-000000000001";

struct Peer {
    reply: RwLock<Reply>,
    reads: AtomicUsize,
    erasing: AtomicBool,
}

#[async_trait::async_trait]
impl AccountStanding for Peer {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(self.erasing.load(Ordering::SeqCst))
    }
}

fn consent(ids: &[&str]) -> Reply {
    Reply::json(
        json!({"consents":[{"client_id":"fixture-client","scopes":"openid proxy",
        "allow_all_services":false, "allowed_service_ids":ids,"legacy_unrestricted":false}]}),
    )
}

fn claims(id: &str) -> Value {
    json!({"active":true,"sub":"owner","aud":"fixture-agent-key-service","scope":"proxy",
        "token_type":"api_key","jti":id,"permissions":["cma:sandbox:use"]})
}

struct Fixture {
    f: DeferredFixture,
    peer: Arc<Peer>,
    app: Router,
}

impl Fixture {
    async fn new() -> Self {
        let peer = Arc::new(Peer {
            reply: RwLock::new(consent(&[DRIVE])),
            reads: AtomicUsize::new(0),
            erasing: AtomicBool::new(false),
        });
        let read = peer.clone();
        let discovery = || async {
            Json(json!({
                "issuer": DOMAIN, "authorization_endpoint": format!("{DOMAIN}/authorize"),
                "token_endpoint": format!("{DOMAIN}/token"), "introspection_endpoint": format!("{DOMAIN}/introspect")
            }))
        };
        let consents = move |headers: HeaderMap| async move {
            assert!(headers[header::AUTHORIZATION] == format!("Bearer {INITIAL}"));
            read.reads.fetch_add(1, Ordering::SeqCst);
            let reply = read.reply.read().await.clone();
            if let Some(gate) = reply.gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
            (reply.status, reply.body)
        };
        let routes = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/api/v1/users/me/consents", get(consents));
        let f = DeferredFixture::with_routes(routes, |mut auth| {
            let state = Arc::get_mut(&mut auth).unwrap();
            state.standing = peer.clone();
            state.nyxid_public_url = DOMAIN.into();
            let config = crate::service_config::ServiceAuthorizationConfig {
                issuer: DOMAIN.parse().unwrap(),
                api_origin: DOMAIN.parse().unwrap(),
            };
            auth.with_service_authorization(true, Some(&config))
        })
        .await;
        f.seed().await;
        let app = grants::router(f.auth.clone()).layer(middleware::from_fn_with_state(
            f.auth.clone(),
            auth::attach_subject,
        ));
        Self { f, peer, app }
    }
    async fn identify(&self, claims: Value) {
        *self.f.provider.agent_introspection.write().await = Some(Reply::json(claims));
    }
    async fn read(&self, claims: Value) -> (StatusCode, Value) {
        self.identify(claims).await;
        let request = Request::get(GRANT)
            .header(
                header::AUTHORIZATION,
                format!("Bearer nyxid_ag_{}", uuid::Uuid::new_v4()),
            )
            .body(Body::empty())
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        let status = response.status();
        if status.is_success() {
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

#[tokio::test]
async fn key_grant_read_preserves_partial_unknown_and_unsupported() {
    let f = Fixture::new().await;
    for id in ["outside", "sandbox"] {
        assert_eq!(
            f.read(claims(id)).await,
            (
                StatusCode::OK,
                json!({"owner":"owner","status":"partial","management_url":MANAGEMENT})
            )
        );
    }
    let mut unsupported = Reply::json(
        json!({"error":"forbidden","error_code":1002,"details":{"reason":"credential_type_unsupported","credential_type":"oauth_client"}}),
    );
    unsupported.status = StatusCode::FORBIDDEN;
    *f.peer.reply.write().await = unsupported;
    assert_eq!(
        f.read(claims("sandbox")).await.1,
        json!({"owner":"owner","status":"unknown","management_access":"unsupported_credential","management_url":MANAGEMENT})
    );
    *f.peer.reply.write().await = Reply::json(json!({}));
    assert_eq!(
        f.read(claims("outside")).await.1,
        json!({"owner":"owner","status":"unknown","management_url":MANAGEMENT})
    );
    assert_eq!(f.f.provider.exchange_requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn key_grant_read_requires_both_permissions_and_current_custody() {
    let f = Fixture::new().await;
    for (field, value) in [
        ("jti", Value::Null),
        ("sub", json!("other")),
        ("aud", json!("other")),
        ("org_id", json!("org")),
        ("exp", json!(1)),
        ("permissions", json!([])),
    ] {
        let mut key = claims("outside");
        key[field] = value;
        let (status, body) = f.read(key).await;
        assert!(matches!(status.as_u16(), 401 | 403), "{field}");
        assert!(body["management_url"].is_null());
    }
    f.f.set_introspection(StatusCode::OK, &[]).await;
    assert_eq!(f.read(claims("sandbox")).await.0, 403);
    f.f.store.remove_subject(&SubjectId::new("owner")).await;
    let (status, body) = f.read(claims("sandbox")).await;
    assert_eq!(status, 403);
    assert_eq!(body["code"], "account_changed");
    assert!(body["detail"].as_str().unwrap().contains("owner"));
    assert_eq!(f.peer.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn other_owner_cannot_inherit_a_grant_read_during_provider_io() {
    let f = Fixture::new().await;
    for change in [
        "subject",
        "id",
        "permission",
        "inactive",
        "erasing",
        "custody",
    ] {
        let gate = Arc::new(Gate::default());
        f.peer.reply.write().await.gate = Some(gate.clone());
        let change_during_read = async {
            gate.reached.notified().await;
            let mut key = claims("initial");
            match change {
                "subject" => key["sub"] = json!("other"),
                "id" => key["jti"] = json!("other"),
                "permission" => key["permissions"] = json!([]),
                "inactive" => key["active"] = json!(false),
                "erasing" => f.peer.erasing.store(true, Ordering::SeqCst),
                _ => {
                    f.f.seed().await;
                }
            };
            f.identify(key).await;
            gate.release.notify_one();
        };
        let ((status, body), ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(f.read(claims("initial")), change_during_read)
        })
        .await
        .unwrap();
        assert!(matches!(status.as_u16(), 403 | 503), "{change}");
        assert!(body["status"].is_null() && body["management_url"].is_null());
        f.peer.erasing.store(false, Ordering::SeqCst);
    }
}
