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
const GITHUB: &str = "00000000-0000-4000-8000-000000000002";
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
        let services =
            |headers: HeaderMap| async move {
                assert!(headers[header::AUTHORIZATION] == format!("Bearer {INITIAL}"));
                let rows = [(DRIVE, "api-drive"), (GITHUB, "api-github")].map(|(id, slug)| json!({
                "id":id,"slug":slug,"is_active":true,"credential_source":{"type":"personal"},
                "resource_uri":format!("{DOMAIN}/api/v1/proxy/s/{slug}")
            }));
                Json(json!({"services":rows}))
            };
        let routes = Router::new()
            .route("/api/v1/user-services", get(services))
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
        let app = grants::router(f.auth.clone())
            .route(grants::START_PATH, axum::routing::post(link))
            .layer(axum::Extension(f.auth.clone()))
            .layer(middleware::from_fn_with_state(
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

// Supply a resolved two-service target. Manager tests cover target resolution.
async fn link(
    axum::Extension(auth): axum::Extension<Arc<auth::AuthState>>,
    axum::Extension(reader): axum::Extension<grants::KeyReader>,
    layer1_public::AuthenticatedCaller(caller): layer1_public::AuthenticatedCaller,
    headers: HeaderMap,
    Json(previous): Json<Option<String>>,
) -> Result<axum::response::Response, grants::RecoveryError> {
    use layer1_public::rest::repository_connection_facts::ConnectionTarget;
    let target = ConnectionTarget::Agent {
        id: layer2_core::AgentId("agent".into()),
    };
    let required = ["api-drive", "api-github"]
        .map(layer2_core::ServiceId::new)
        .into();
    grants::OwnerLink::new(&target, false)?
        .for_key(
            &auth,
            &reader,
            &headers,
            &caller,
            &required,
            previous.as_deref(),
        )
        .await
}

impl Fixture {
    async fn follow(&self, id: &str, previous: Value) -> (StatusCode, Value) {
        self.identify(claims(id)).await;
        let request = Request::post(grants::START_PATH)
            .header(header::HOST, "attacker.example.test")
            .header(
                header::AUTHORIZATION,
                format!("Bearer nyxid_ag_{}", uuid::Uuid::new_v4()),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(previous.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        assert!(!response.headers().contains_key(header::LOCATION));
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(self.f.store.login_attempt_count().await, 0);
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
}

#[tokio::test]
async fn owner_link_is_only_a_canonical_cma_destination() {
    let f = Fixture::new().await;
    let (status, body) = f.follow("external", Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body.as_object().unwrap().len(), 2);
    let url = url::Url::parse(body["owner_url"].as_str().unwrap()).unwrap();
    assert_eq!(
        url.origin().ascii_serialization(),
        "https://cma.example.test"
    );
    assert_eq!(url.path(), grants::START_PATH);
    assert!(url.fragment().is_none() && url.username().is_empty() && url.password().is_none());
    let fields: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(fields.len(), 2);
    assert_eq!(fields["target"], r#"{"type":"agent","id":"agent"}"#);
    assert_eq!(fields["scope"].len(), 64);
    assert_eq!(f.follow("sandbox", Value::Null).await.1, body);
    assert_eq!(
        f.follow("external", json!("https://foreign.example.test/"))
            .await
            .0,
        409
    );
}

#[tokio::test]
async fn partial_consent_is_not_completion_for_the_requested_services() {
    let f = Fixture::new().await;
    let (_, body) = f.follow("sandbox", Value::Null).await;
    assert_eq!(body["status"], "authorization_required");
    let url = &body["owner_url"];
    for (ids, expected) in [
        (vec![GITHUB], "authorization_required"),
        (vec![], "authorization_required"),
        (vec![DRIVE, GITHUB], "authorized"),
    ] {
        *f.peer.reply.write().await = consent(&ids);
        let (status, result) = f.follow("sandbox", url.clone()).await;
        assert_eq!(status, 200);
        assert_eq!(result["status"], expected);
        assert_eq!(&result["owner_url"], url);
    }
    let mut unsupported = Reply::json(
        json!({"error":"forbidden","error_code":1002,"details":{"reason":"credential_type_unsupported","credential_type":"oauth_client"}}),
    );
    unsupported.status = StatusCode::FORBIDDEN;
    *f.peer.reply.write().await = unsupported;
    assert_eq!(
        f.follow("sandbox", url.clone()).await.1["status"],
        "unknown"
    );
    *f.peer.reply.write().await = Reply::json(json!({}));
    assert_eq!(f.follow("sandbox", url.clone()).await.0, 503);
}
