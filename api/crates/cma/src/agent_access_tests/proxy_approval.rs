//! Exercise agent-key and signed-person HTTP approval and reload the admitted authority on a fresh reader.
use super::{AgentAccessService, SandboxPolicy};
use crate::auth::nyxid_proxy::{jwt::Signer, HEADER};
use crate::auth::{
    attach_subject, keys::scope_plan_fixture, persistence::*, AuthMode, AuthState, ProviderMetadata,
};
use crate::store::agent_access_requests::{AgentAccessDecision, AgentAccessPhase};
use axum::{body::Body, http::Request, routing::post, Json};
use axum::{http::StatusCode, routing::get, Router};
use layer2_core::{Authorization, Capability, ServiceId, SubjectId};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt as _;

#[path = "proxy_approval/coverage_tests.rs"]
mod coverage_tests;
#[path = "proxy_approval/direct_tests.rs"]
mod direct_tests;
#[path = "proxy_approval/nyxbot_tests.rs"]
mod nyxbot_tests;
#[path = "proxy_approval/owner_tests.rs"]
mod owner_tests;
#[path = "proxy_approval/personal_access_tests.rs"]
mod personal_access_tests;

fn reader(base: &str, store: Arc<MemoryAuthStore>) -> Arc<AuthState> {
    AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: base.into(),
            client_id: "receiver".into(),
            client_secret: Default::default(),
            public_url: "https://cma.example/agent-manager".into(),
        },
        None,
        store,
    )
    .with_agent_key_service(Some("cma-service".into()))
    .with_oauth_api_resource(Some(personal_access_tests::RESOURCE.into()))
    .with_identity_proxy(
        true,
        Some("https://nyx.example".into()),
        Some(format!("{base}/jwks")),
        None,
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_proxy_approval_outside_key_rechecks_replay_but_never_controls_execution() {
    let Fixture {
        client,
        name,
        requests,
        pending,
        path,
        active,
        base,
        server,
        store,
        metadata,
        app,
        ..
    } = fixture(true).await;
    let owner = SubjectId::new("owner");
    let send = |jti: &str, id: &str| {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut signed = json!({"sub":"owner","iss":"https://nyx.example","aud":"https://cma.example/agent-manager",
            "iat":at,"exp":at+60,"nyx_service_id":"cma-service","permissions":["cma:sandbox:use"]});
        signed["principal_kind"] = json!("agent");
        signed["owner_sub"] = json!("owner");
        signed["api_key_id"] = json!(id);
        signed["jti"] = json!(jti);
        let request = Request::post(path.as_str())
            .header(HEADER, Signer::primary().token(&signed, "key-1"))
            .header("authorization", format!("Bearer {}{}", "nyx_", "fixture"))
            .header("content-type", "application/json")
            .header("idempotency-key", "outside-approval")
            .body(Body::from(json!({"services":["calendar"]}).to_string()))
            .unwrap();
        app.clone().oneshot(request)
    };
    assert_eq!(
        send("mismatch", "other").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    // Detached revocation rows count even before the Sandbox projection catches up.
    let revocations = client
        .database(&name)
        .collection::<mongodb::bson::Document>("sandbox_credential_revocations");
    let target = pending.requester.sandbox_id.as_str();
    let inserted = revocations
        .insert_one(mongodb::bson::doc! {
            "sandbox_id":target,"owner":owner.as_str(),"provider_key_id":"outside"
        })
        .await
        .unwrap()
        .inserted_id;
    assert_eq!(
        send("revoking", "outside").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        requests
            .agent_access_request(&pending.id)
            .await
            .unwrap()
            .unwrap(),
        pending
    );
    revocations
        .delete_one(mongodb::bson::doc! {"_id":inserted})
        .await
        .unwrap();
    let result = send("first", "outside").await.unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    let read = || requests.agent_access_request(&pending.id);
    let approved = read().await.unwrap().unwrap();
    assert_eq!(approved.phase, AgentAccessPhase::Connecting);
    assert_eq!(
        send("replay", "outside").await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(read().await.unwrap().unwrap(), approved);
    let Some(AgentAccessDecision::Approved {
        authorization: saved,
        ..
    }) = approved.decision
    else {
        panic!("expected approval")
    };
    assert!(saved.authority_id.starts_with("personal:"));
    let reopened = reader(&base, store);
    *reopened.fixture_metadata().write().await = Some(metadata);
    active.store(false, Ordering::SeqCst);
    assert!(reopened
        .retained_owner_service_authority(&owner, &saved)
        .await
        .is_ok());
    assert!(reopened
        .retained_owner_service_authority(&SubjectId::new("other"), &saved)
        .await
        .is_err());
    assert_eq!(
        send("after-removal", "outside").await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(read().await.unwrap().unwrap().revision, approved.revision);
    server.abort();
    client.database(&name).drop().await.unwrap();
}

struct Fixture {
    client: mongodb::Client,
    name: String,
    requests: Arc<crate::store::MongoSandboxStore>,
    pending: crate::store::agent_access_requests::AgentAccessRecord,
    path: String,
    active: Arc<AtomicBool>,
    mints: Arc<std::sync::atomic::AtomicUsize>,
    detail: Arc<std::sync::Mutex<Value>>,
    base: String,
    server: tokio::task::JoinHandle<()>,
    store: Arc<MemoryAuthStore>,
    metadata: ProviderMetadata,
    auth: Arc<AuthState>,
    app: Router,
}

async fn sign_in(store: &MemoryAuthStore) {
    let owner = SubjectId::new("owner");
    store
        .put_subject(SubjectAuthState::new(
            owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("owner-fixture".into()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        ))
        .await
        .unwrap();
}

async fn fixture(retain: bool) -> Fixture {
    make_fixture(retain, false, "calendar").await
}

async fn make_fixture(retain: bool, scoped: bool, requested: &str) -> Fixture {
    use crate::store::agent_access_requests::tests::{approved_fixture, approved_scoped_fixture};
    let (client, name, requests, first) = if scoped {
        approved_scoped_fixture().await
    } else {
        approved_fixture().await
    };
    requests
        .fail_access_request(first.lease.as_ref().unwrap(), "fixture_complete")
        .await
        .unwrap();
    let mut proposal = first.proposal.clone();
    proposal.request_key = "external-approval".into();
    proposal.services = vec![requested.into()];
    let pending = requests
        .request_agent_access(first.requester.clone(), proposal)
        .await
        .unwrap();
    let path = format!(
        "/api/v1/agents/{}/access-requests/{}/approve",
        pending.requester.agent_id, pending.id
    );
    let active = Arc::new(AtomicBool::new(true));
    let introspection = active.clone();
    let live = active.clone();
    let detail = Arc::new(std::sync::Mutex::new(
        json!({"id":"outside","credential_source":{"type":"personal"},
        "purpose":"general","scopes":"proxy read","state_version":3,
        "allow_all_services":false,"allow_all_nodes":false,"allow_auto_connected_services":false,
        "allowed_service_ids":["cma-route","calendar-route"],"allowed_node_ids":["route-node","cma-node"]}),
    ));
    let key = detail.clone();
    let mints = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let issued = mints.clone();
    let provider=Router::new()
        .route("/token",post(||async{Json(json!({"access_token":"renewed-owner","expires_in":3600}))}))
        .route("/api/v1/api-keys",post(move |Json(body):Json<Value>|{
            let n = issued.fetch_add(1, Ordering::SeqCst)+1;
            async move { Json(json!({"id":format!("replacement-{n}"),"full_key":format!("synthetic-{n}"),
                "scopes":"proxy read","state_version":n,"allowed_service_ids":body["allowed_service_ids"],
                "allowed_node_ids":body["allowed_node_ids"],"allow_all_services":false,"allow_all_nodes":false})) }
        }))
        .route("/jwks",get(||async{Json(json!({"keys":[Signer::primary().key("key-1")]}))}))
        .route("/userinfo",get(||async{Json(json!({"sub":"owner","permissions":["cma:sandbox:use"]}))}))
        .route("/introspect",post(move |form:String|{
            let active=introspection.load(Ordering::SeqCst);
            async move{
                if form.contains("token_type_hint=api_key"){
                    if !active {return Json(json!({"active":false}));}
                    let subject = if form.contains("foreign") {"other"} else {"owner"};
                    let parent = if form.contains("second") {"second"} else {"outside"};
                    let mut evidence=json!({"active":true,"token_type":"api_key","scope":"proxy","aud":"cma-service",
                        "sub":subject,"jti":parent,"permissions":["cma:sandbox:use"]});
                    if form.contains("fixture") {
                        evidence["principal_kind"]=json!("agent");
                        evidence["owner_sub"]=json!(subject);
                        evidence["api_key_id"]=json!("outside");
                    }
                    Json(evidence)
                } else if let Some(reply) = personal_access_tests::introspection(&form) {
                    Json(reply)
                } else {Json(json!({"active":true,"sub":"owner","permissions":["cma:sandbox:use"]}))}
            }
        }))
        .route("/api/v1/user-services",get(||async{Json(json!([
            {"id":"cma-route","catalog_service_id":"cma-service","is_active":true},
            {"id":"baseline","slug":"chrono-llm-public","is_active":true},
            {"id":"tools","slug":"ornn-api","is_active":true},
            {"id":"existing","slug":"original-service","is_active":true},
            {"id":"calendar-route","slug":"calendar","is_active":true}
        ]))}))
        .route("/api/v1/api-keys/scope-plan",post(|Json(request):Json<Value>|async move{
            let node = if request["selected_service_ids"] == json!(["cma-route"]) { "cma-node" } else { "route-node" };
            let mut plan = scope_plan_fixture("owner",&request,&[node]);
            for grant in plan["services"].as_array_mut().unwrap() {
                grant["auto_connected"] = (grant["user_service_id"] == "calendar-route").into();
            }
            Json(plan)
        }))
        .route("/api/v1/api-keys/{id}",get(move |axum::extract::Path(id):axum::extract::Path<String>|{
            let mut value=key.lock().unwrap().clone();
            if id=="second" { value["id"]=id.into(); }
            value["is_active"]=true.into();
            let exists=live.load(Ordering::SeqCst);
            async move { if exists {Ok(Json(value))} else {Err(StatusCode::NOT_FOUND)} }
        }));
    let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, provider).await.unwrap() });
    let store = Arc::new(MemoryAuthStore::default());
    if retain {
        sign_in(&store).await;
    }
    let metadata = ProviderMetadata {
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/token"),
        userinfo_endpoint: Some(format!("{base}/userinfo")),
        introspection_endpoint: Some(format!("{base}/introspect")),
    };
    let auth = reader(&base, store.clone());
    *auth.fixture_metadata().write().await = Some(metadata.clone());
    let service = AgentAccessService::new(
        requests.clone(),
        auth.clone(),
        Arc::new(SandboxPolicy {
            baseline_services: if scoped {
                vec![
                    ServiceId::new("chrono-llm-public"),
                    ServiceId::new("ornn-api"),
                ]
            } else {
                vec![]
            },
            ..Default::default()
        }),
    )
    .with_proxy_approvals(auth.clone());
    let app = layer1_public::rest::agent_access_requests_router(service).layer(
        axum::middleware::from_fn_with_state(auth.clone(), attach_subject),
    );

    Fixture {
        client,
        name,
        requests,
        pending,
        path,
        active,
        base,
        server,
        store,
        metadata,
        app,
        auth,
        detail,
        mints,
    }
}

impl Fixture {
    async fn person(
        &self,
        subject: &str,
        kind: Option<&str>,
        expired: bool,
        jti: &str,
    ) -> StatusCode {
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - if expired { 61 } else { 0 };
        let mut signed = json!({"sub":subject, "iss":"https://nyx.example",
            "aud":"https://cma.example/agent-manager","iat":at, "exp":at+60, "jti":jti,
            "nyx_service_id":"cma-service","permissions":["cma:sandbox:use"]});
        if let Some(kind) = kind {
            signed["principal_kind"] = json!(kind);
        }
        // The proxy sends only the signed identity. No cookie or Authorization.
        let request = Request::post(self.path.as_str())
            .header(HEADER, Signer::primary().token(&signed, "key-1"))
            .header("content-type", "application/json")
            .header("idempotency-key", "person-approval")
            .body(Body::from(json!({"services":["calendar"]}).to_string()))
            .unwrap();
        self.app.clone().oneshot(request).await.unwrap().status()
    }

    async fn close(self) {
        self.server.abort();
        self.client.database(&self.name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_proxy_approval_person_needs_own_current_explicit_sign_in() {
    let f = fixture(true).await;
    f.active.store(false, Ordering::SeqCst);
    let read = || f.requests.agent_access_request(&f.pending.id);
    assert_eq!(
        f.person("other", Some("person"), false, "foreign").await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        f.person("owner", Some("person"), true, "expired").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.person("owner", None, false, "unspecified").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.person("owner", Some("agent"), false, "no-key").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(read().await.unwrap().unwrap(), f.pending);
    assert_eq!(
        f.person("owner", Some("person"), false, "signed").await,
        StatusCode::OK
    );
    let approved = read().await.unwrap().unwrap();
    assert_eq!(approved.phase, AgentAccessPhase::Connecting);
    let Some(AgentAccessDecision::Approved { authorization, .. }) = &approved.decision else {
        panic!("expected approval")
    };
    assert!(authorization.authority_id.starts_with("personal:"));
    assert!(f
        .auth
        .retained_personal_owner_authority(&f.pending.requester.owner, authorization)
        .await
        .is_ok());
    assert_eq!(
        f.person("owner", Some("person"), false, "again").await,
        StatusCode::OK
    );
    assert_eq!(read().await.unwrap().unwrap(), approved);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_proxy_approval_without_owner_authority_stays_pending_until_sign_in() {
    let f = fixture(false).await;
    assert_eq!(
        f.person("owner", None, false, "missing").await,
        StatusCode::FORBIDDEN
    );
    for kind in ["signed", "direct", "forwarded"] {
        f.require_login(kind).await;
    }
    f.store
        .put_subject(SubjectAuthState::new(
            SubjectId::new("owner"),
            Authorization::none(),
            Default::default(),
            None,
        ))
        .await
        .unwrap();
    f.require_login("profile-only").await;
    sign_in(&f.store).await;
    assert_eq!(
        f.person("owner", Some("person"), false, "retry").await,
        StatusCode::OK
    );
    f.close().await;
}
