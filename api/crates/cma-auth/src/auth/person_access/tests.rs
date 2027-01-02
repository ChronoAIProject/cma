#[path = "publication_tests.rs"]
mod publication_tests;

#[path = "admission_tests.rs"]
mod admission_tests;

#[path = "availability_tests.rs"]
mod availability_tests;

#[path = "offer_tests.rs"]
mod offer_tests;

#[path = "request_order_tests.rs"]
mod request_order_tests;

#[path = "press_tests.rs"]
mod press_tests;

#[path = "renewal_tests.rs"]
mod renewal_tests;

#[path = "review_tests.rs"]
mod review_tests;

#[path = "target_tests.rs"]
mod target_tests;

use super::fetch::{self, Evidence};
use super::publish::Fetched;
use crate::{
    auth::{
        persistence::{test_observer::ObservedAuthStore, MemoryAuthStore},
        AuthMode, AuthState, RequestAuth,
    },
    person_access::{FetchAnswer, Renewal},
    AuthStore, DurableSubjectTokens, SecretValue, SubjectAuthState,
};
use axum::{
    extract::Path,
    http::{header, HeaderMap, StatusCode},
    routing::{delete, post},
    Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use layer2_core::{
    resource_access::CredentialSource, sandbox::agent_io::ApprovalOrigin, Authorization,
    Capability, SubjectId,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{atomic::Ordering, Arc, Mutex},
    time::{Duration, SystemTime},
};

const RESOURCE: &str = "https://issuer.example.test/api/v1/proxy/s/cma";
const ISSUER: &str = "https://issuer.example.test";
const LINK: &str = "https://issuer.example.test/oauth-consent?app=client&service=one%2Btwo";

async fn ask(auth: &AuthState, owner: &SubjectId, evidence: Evidence<'_>) -> fetch::Reply {
    let mark = auth.store.access_mark(owner).await.unwrap().unwrap();
    fetch::ask(auth, owner, evidence, mark).await
}

fn success(id: &str) -> Value {
    json!({"binding_id":id, "access_token":personal_token(), "token_type":"Bearer",
        "expires_in":300, "scope":"openid email proxy roles profile",
        "services":[], "limited":false})
}

fn request() -> RequestAuth {
    RequestAuth {
        binding: None,
        subject: SubjectId::new("owner"),
        credential_source: CredentialSource::Independent { expires_at: None },
        delegated_credential: None,
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
        profile: crate::profile::Profile {
            display_name: Some("Owner".into()),
            ..Default::default()
        },
        asserted_person: true,
        approval_origin: ApprovalOrigin::Person,
    }
}

#[derive(Default)]
struct Calls {
    service_reads: usize,
    review_order: Vec<&'static str>,
    signing_key_reads: usize,
    proof_headers: Vec<String>,
    expired_sign_in: Option<StatusCode>,
    held_verification: Option<Arc<crate::auth::persistence::test_observer::ReadGate>>,
    held_exchange: Option<Arc<crate::auth::persistence::test_observer::ReadGate>>,
    verification_reads: usize,
    introspections: usize,
    introspection_override: Option<Value>,
    sign_in_reads: usize,
    probes: usize,
    probe_reply: Option<(u16, String)>,
    exchanges: usize,
    end_handle: bool,
    refuse_handle: bool,
    fail_return: bool,
    held_return: Option<Arc<crate::auth::persistence::test_observer::ReadGate>>,
    renewed: Option<String>,
    posts: HashMap<String, (Value, Value, Value)>,
    returns: Vec<(String, Value, Value)>,
}

struct Fixture {
    auth: Arc<AuthState>,
    store: Arc<MemoryAuthStore>,
    observed: Arc<ObservedAuthStore>,
    calls: Arc<Mutex<Calls>>,
    server: tokio::task::JoinHandle<()>,
    issuer: Arc<crate::auth::keys::KeyIssuer>,
}

fn claims(headers: &HeaderMap) -> (Value, Value) {
    assert_eq!(
        headers[header::AUTHORIZATION],
        format!("Basic {}", STANDARD.encode("client:fixture"))
    );
    let mut parts = headers["dpop"].to_str().unwrap().split('.');
    let mut part = || {
        serde_json::from_slice::<Value>(&URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap())
            .unwrap()
    };
    (part()["jwk"].clone(), part())
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(replies: Vec<(u16, String)>) -> Self {
        Self::configured(replies, false).await
    }

    async fn configured(replies: Vec<(u16, String)>, proxy: bool) -> Self {
        let fixture = Self::unprobed(replies, proxy).await;
        fixture
            .auth
            .access_offer
            .record(crate::person_access::OfferState::Offered);
        fixture
    }

    async fn unprobed(replies: Vec<(u16, String)>, proxy: bool) -> Self {
        let calls = Arc::new(Mutex::new(Calls::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = format!("http://{}", listener.local_addr().unwrap());
        let jwks = calls.clone();
        let app = Router::new()
            .route("/jwks", axum::routing::get(move || {
                jwks.lock().unwrap().signing_key_reads += 1;
                async {
                axum::Json(json!({"keys":[crate::auth::nyxid_proxy::jwt::Signer::primary().key("test-key")]}))
            }}))
            .route(
                "/oauth/bindings",
                post({
                    let calls = calls.clone();
                    move |headers: HeaderMap, body: String| {
                        let mut calls = calls.lock().unwrap();
                        let (status, response) = if body == "{}" {
                            assert!(headers[header::AUTHORIZATION] == format!("Basic {}", STANDARD.encode("client:fixture")));
                            assert_eq!(headers[header::CONTENT_TYPE], "application/json");
                            assert!(!headers.contains_key("dpop"));
                            assert!(!headers.contains_key(crate::auth::nyxid_proxy::HEADER));
                            calls.probes += 1;
                            calls.probe_reply.clone().unwrap_or_else(|| (400, json!({"error":"invalid_request"}).to_string()))
                        } else {
                            let (key, proof) = claims(&headers);
                            calls.proof_headers.push(headers["dpop"].to_str().unwrap().to_owned());
                            let index = calls.posts.len();
                            let (status, response) = replies.get(index).cloned().unwrap_or_else(|| {
                                (201, success(&format!("binding-{index}")).to_string())
                            });
                            let id = serde_json::from_str::<Value>(&response)
                                .ok()
                                .and_then(|v| v["binding_id"].as_str().map(str::to_owned))
                                .unwrap_or_else(|| format!("reply-{index}"));
                            let body = serde_json::from_str::<Value>(&body).unwrap();
                            calls.posts.insert(id, (key, proof, body));
                            (status, response)
                        };
                        async move {
                            let mut headers = HeaderMap::new();
                            headers
                                .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                            headers.insert(header::RETRY_AFTER, "7".parse().unwrap());
                            if status == 0 {
                                std::future::pending::<()>().await;
                            }
                            if status == 307 {
                                headers
                                    .insert(header::LOCATION, "/oauth/bindings".parse().unwrap());
                            }
                            (StatusCode::from_u16(status).unwrap(), headers, response)
                        }
                    }
                }),
            )
            .route(
                "/oauth/bindings/{id}",
                delete({
                    let calls = calls.clone();
                    move |Path(id): Path<String>, headers: HeaderMap| {
                        let (key, proof) = claims(&headers);
                        let mut calls = calls.lock().unwrap();
                        calls.returns.push((id, key, proof));
                        let fail = calls.fail_return;
                        let gate = calls.held_return.take();
                        async move {
                            if let Some(gate) = gate {
                                gate.reached.notify_one();
                                gate.release.notified().await;
                            }
                            if fail {
                                StatusCode::SERVICE_UNAVAILABLE
                            } else {
                                StatusCode::NO_CONTENT
                            }
                        }
                    }
                }),
            );
        let service_calls = calls.clone();
        let app = app.route("/api/v1/user-services",axum::routing::get(move || {
            {
                let mut calls = service_calls.lock().unwrap();
                calls.service_reads += 1;
                calls.review_order.push("connections");
            }
            async {
            axum::Json(json!([
                {"id":"first","slug":"model","credential_source":{"type":"personal"},"is_active":true},
                {"id":"team","slug":"repo","credential_source":{"type":"org","allowed":true},"is_active":true},
                {"id":"mine","slug":"repo","credential_source":{"type":"personal"},"is_active":true},
                {"id":"other","slug":"tools","credential_source":{"type":"org","allowed":true},"is_active":true},
                {"id":"viewer","slug":"view","credential_source":{"type":"org","allowed":false},"is_active":true},
                {"id":"paused","slug":"disabled","credential_source":{"type":"personal"},"is_active":false}
            ]))
        }}));
        let exchange = calls.clone();
        let app = app.route("/oauth/token",post(move |headers:HeaderMap| async move {
            let gate = {
                let mut calls = exchange.lock().unwrap();
                calls.exchanges += 1;
                calls.review_order.push("renew");
                if let Some(proof) = headers.get("dpop") {
                    calls.proof_headers.push(proof.to_str().unwrap().to_owned());
                }
                calls.held_exchange.take()
            };
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
            if headers.contains_key("dpop") && exchange.lock().unwrap().refuse_handle {
                (StatusCode::FORBIDDEN, axum::Json(json!({"error":"exchange_not_allowed"})))
            } else if headers.contains_key("dpop") && !exchange.lock().unwrap().end_handle {
                (StatusCode::OK, axum::Json(json!({"token_type":"Bearer","access_token":exchange.lock().unwrap().renewed.clone().unwrap_or_else(renewed_token),"expires_in":300})))
            } else {
                (StatusCode::BAD_REQUEST, axum::Json(json!({"error":"invalid_grant"})))
            }
        }));
        let userinfo = calls.clone();
        let introspect = calls.clone();
        let app = app.route("/userinfo", axum::routing::get(move |headers: HeaderMap| {
            let mut observed = userinfo.lock().unwrap();
            observed.verification_reads += 1;
            observed.sign_in_reads += usize::from(headers[header::AUTHORIZATION] == "Bearer interactive");
            let gate = observed.held_verification.take();
            let refusal = observed.expired_sign_in.filter(|_| headers[header::AUTHORIZATION] == "Bearer interactive");
            async move {
                if let Some(gate) = gate {
                    gate.reached.notify_one();
                    gate.release.notified().await;
                }
                (refusal.unwrap_or(StatusCode::OK), axum::Json(json!({"sub":"owner", "permissions":["cma:sandbox:use"]})))
            }
        })).route("/introspect", post(move |body: String| {
            let mut calls = introspect.lock().unwrap();
            calls.introspections += 1;
            let override_body = calls.introspection_override.clone();
            async move {
            let mut response = json!({"sub":"owner","active":true,"permissions":["cma:sandbox:use"],
                "scope":"proxy","token_type":"access","resource":[RESOURCE],
                "exp":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs()+300});
            let access = body.split('&').find_map(|field|field.strip_prefix("token="));
            if let Some(claims) = access.and_then(crate::auth::oauth_commands::claims) {
                response["resource"] = claims["resources"].clone();
                response["scope"] = claims["scope"].clone();
            }
            if body.contains("token_type_hint=api_key") {
                response["aud"] = json!("service");
                response["token_type"] = json!("api_key");
                response["jti"] = json!("fixture-agent");
                response.as_object_mut().unwrap().remove("resource");
            }
            axum::Json(override_body.unwrap_or(response))
        }}));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let store = Arc::new(MemoryAuthStore::default());
        let observed = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let auth = AuthState::with_store_and_nyxid_public_url(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: ISSUER.into(),
                client_id: "client".into(),
                client_secret: "fixture".into(),
                public_url: "https://client.example.test".into(),
            },
            None,
            observed.clone(),
            Some(ISSUER.into()),
        )
        .with_internal_base_url(Some(&local))
        .with_agent_key_service(Some("service".into()))
        .with_oauth_api_resource(Some(RESOURCE.into()))
        .with_identity_proxy(
            proxy,
            Some(ISSUER.into()),
            Some(format!("{local}/jwks")),
            None,
        )
        .unwrap();
        *auth.metadata.write().await = Some(crate::auth::ProviderMetadata {
            authorization_endpoint: format!("{local}/authorize"),
            token_endpoint: format!("{local}/oauth/token"),
            userinfo_endpoint: Some(format!("{local}/userinfo")),
            introspection_endpoint: Some(format!("{local}/introspect")),
        });
        Self {
            auth,
            store,
            observed,
            calls,
            server,
            issuer: Arc::new(crate::auth::keys::KeyIssuer::new(
                reqwest::Client::new(),
                local,
                "deployment",
            )),
        }
    }

    async fn fetch(&self) -> Fetched {
        let answer = ask(
            &self.auth,
            &request().subject,
            Evidence::Identity("signed-identity"),
        )
        .await;
        assert_eq!(answer.answer, FetchAnswer::Fetched);
        answer.access.unwrap()
    }

    fn check_returns(&self, count: usize) {
        let calls = self.calls.lock().unwrap();
        assert_eq!(calls.returns.len(), count);
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (id, key, proof) in &calls.returns {
            let (initial, post, _) = &calls.posts[id];
            assert!(ids.insert(id));
            assert!(keys.insert(key.to_string()));
            assert_eq!(initial, key);
            assert_ne!(post["jti"], proof["jti"]);
            assert_eq!(post["htu"], format!("{ISSUER}/oauth/bindings"));
            assert_eq!(post["htm"], "POST");
            assert_eq!(proof["htm"], "DELETE");
            assert_eq!(proof["htu"], format!("{ISSUER}/oauth/bindings/{id}"));
        }
    }

    async fn sign_in(&self) {
        self.auth
            .store_sign_in(
                request().subject,
                DurableSubjectTokens {
                    access_token: SecretValue::new("interactive".into()),
                    refresh_token: Some(SecretValue::new("interactive-renewal".into())),
                    expires_at: SystemTime::now() + Duration::from_secs(3600),
                },
                Authorization::none(),
                Default::default(),
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn ten_initial_fetches_publish_one_complete_row_and_return_nine_distinct_bindings() {
    let f = Fixture::new(vec![]).await;
    let barrier = tokio::sync::Barrier::new(10);
    let rows = futures_util::future::join_all((0..10).map(|_| async {
        let fetched = f.fetch().await;
        barrier.wait().await;
        f.auth
            .publish_access(&request(), None, fetched)
            .await
            .unwrap()
    }))
    .await;
    let winner = f.store.subject(&request().subject).await.unwrap().unwrap();
    assert!(rows
        .iter()
        .all(|r| r.incarnation == winner.incarnation && r.access_handle == winner.access_handle));
    assert_eq!(winner.revision, 1);
    assert_eq!(winner.token_generation, 1);
    assert_eq!(winner.authorization, request().authorization);
    assert_eq!(winner.profile.display_name.as_deref(), Some("Owner"));
    assert_eq!(winner.renewal(), Renewal::Handle);
    assert_eq!(
        winner.tokens.unwrap().access_token.expose(),
        personal_token()
    );
    assert_eq!(
        *f.observed.access_wakes.lock().unwrap(),
        [request().subject]
    );
    f.check_returns(9);
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.posts.len(), 10);
    assert!(calls
        .returns
        .iter()
        .all(|(id, _, _)| id != winner.access_handle.as_ref().unwrap().binding_id.expose()));
    assert!(calls
        .posts
        .values()
        .all(|(_, _, body)| body["subject_token"] == "signed-identity"
            && body["subject_token_type"]
                == "urn:nyxid:params:oauth:token-type:identity-assertion"));
}

#[tokio::test]
async fn an_expired_mark_returns_the_unused_binding_and_a_new_mark_works() {
    let f = Fixture::new(vec![]).await;
    let pending = f.fetch().await;
    let mark = pending.mark.clone();
    f.store.remove_subject(&request().subject).await;
    let fresh = f.fetch().await;
    assert_ne!(mark, fresh.mark);
    assert!(f
        .auth
        .publish_access(&request(), None, pending)
        .await
        .is_err());
    f.check_returns(1);
    f.auth
        .publish_access(&request(), None, fresh)
        .await
        .unwrap();
    f.check_returns(1);
}

#[tokio::test]
async fn sign_in_wins_before_or_after_binding_publication() {
    for sign_in_first in [false, true] {
        let f = Fixture::new(vec![]).await;
        let fetched = f.fetch().await;
        if sign_in_first {
            f.sign_in().await;
        }
        let seen = f
            .auth
            .publish_access(&request(), None, fetched)
            .await
            .unwrap();
        if !sign_in_first {
            assert_eq!(seen.renewal(), Renewal::Handle);
            f.sign_in().await;
        } else {
            assert_eq!(seen.renewal(), Renewal::SignIn);
        }
        let row = f.store.subject(&request().subject).await.unwrap().unwrap();
        assert_eq!(row.access_handle, seen.access_handle);
        assert_eq!(row.renewal(), Renewal::SignIn);
        f.check_returns(usize::from(sign_in_first));
    }
}

#[tokio::test]
async fn a_lost_acknowledgement_keeps_the_committed_binding_and_an_unreadable_winner() {
    for replace in [false, true] {
        for unreadable in [false, true] {
            let f = Fixture::new(vec![]).await;
            let previous = replace.then(|| {
                SubjectAuthState::new(
                    request().subject,
                    Authorization::none(),
                    Default::default(),
                    None,
                )
            });
            if let Some(row) = &previous {
                f.store.put_subject(row.clone()).await.unwrap();
            }
            let fetched = f.fetch().await;
            let handle = fetched.handle.clone();
            f.observed.lose_subject_ack.store(true, Ordering::SeqCst);
            f.observed
                .fail_subject_read
                .store(unreadable, Ordering::SeqCst);
            let result = f
                .auth
                .publish_access(&request(), previous.as_ref(), fetched)
                .await;
            assert_eq!(result.is_err(), unreadable);
            assert_eq!(
                f.observed.access_wakes.lock().unwrap().len(),
                usize::from(!unreadable)
            );
            let winner = f.store.subject(&request().subject).await.unwrap().unwrap();
            assert_eq!(winner.access_handle, Some(handle));
            if let Some(prior) = previous {
                assert_ne!(winner.incarnation, prior.incarnation);
                assert_eq!(winner.revision, prior.revision + 1);
                assert_eq!(winner.token_generation, prior.token_generation + 1);
            }
            f.check_returns(0);
        }
    }
}

#[tokio::test]
async fn an_insert_applied_after_an_empty_readback_still_owns_its_binding() {
    let f = Fixture::new(vec![]).await;
    let fetched = f.fetch().await;
    let handle = fetched.handle.clone();
    f.observed
        .defer_subject_insert
        .store(true, Ordering::SeqCst);
    assert!(f
        .auth
        .publish_access(&request(), None, fetched)
        .await
        .is_err());
    assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    f.check_returns(0);
    assert!(f.observed.access_wakes.lock().unwrap().is_empty());
    let pending = f.observed.pending_subject.lock().unwrap().take().unwrap();
    assert!(f.store.insert_subject(pending).await.unwrap());
    let row = f.store.subject(&request().subject).await.unwrap().unwrap();
    assert_eq!(row.access_handle, Some(handle));
    f.check_returns(0);
}

#[tokio::test]
async fn an_unusable_created_binding_is_returned_without_publishing() {
    for field in [
        "access_token",
        "token_type",
        "expires_in",
        "scope",
        "services",
        "limited",
    ] {
        let mut body = success("opaque-id");
        body.as_object_mut().unwrap().remove(field);
        let f = Fixture::new(vec![(201, body.to_string())]).await;
        let answer = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
        assert_eq!(answer.answer, FetchAnswer::Unclear);
        assert!(answer.access.is_none());
        f.check_returns(1);
    }
    for (field, value) in [
        ("error", Value::Null),
        ("error", json!("invalid_grant")),
        ("limited", json!(true)),
        ("limited", json!("false")),
        ("refresh_token", json!("unexpected")),
        ("token_type", json!("DPoP")),
        ("expires_in", json!(0)),
        ("expires_in", json!(301)),
        ("access_token", json!("a b")),
        ("scope", json!("openid profile email roles offline_access")),
        ("scope", json!("openid profile email roles roles")),
        ("scope", json!("openid profile email roles proxy proxy")),
        ("services", json!(["active", "  "])),
    ] {
        let mut body = success("opaque-id");
        body[field] = value;
        let f = Fixture::new(vec![(201, body.to_string())]).await;
        let answer = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
        assert_eq!(answer.answer, FetchAnswer::Unclear);
        f.check_returns(1);
        assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn only_explicit_provider_wide_refusals_suppress_the_next_exchange() {
    use FetchAnswer::*;
    for (status, body, answer, remembered) in [
        (
            403,
            json!({"error":"exchange_not_allowed"}),
            NotOffered,
            true,
        ),
        (404, Value::Null, NotKnown, true),
        (405, Value::Null, NotKnown, true),
        (
            409,
            json!({"error":"consent_required","consent_url":LINK}),
            ConsentNeeded,
            false,
        ),
        (
            403,
            json!({"error":"person_required","consent_url":LINK}),
            PersonNeeded,
            false,
        ),
        (409, json!({"error":"proof_used"}), ProofRefused, false),
        (400, json!({"error":"invalid_proof"}), ProofRefused, false),
        (
            409,
            json!({"error":"account_inactive"}),
            AccountClosed,
            false,
        ),
        (400, json!({"error":"unknown"}), Unclear, false),
        (
            409,
            json!({"error":"consent_required","binding_id":"unexpected"}),
            Unclear,
            false,
        ),
        (503, json!({"error":"account_inactive"}), Unclear, false),
        (429, json!({"error":"consent_required"}), Unclear, false),
        (307, Value::Null, Unclear, false),
    ] {
        let f = Fixture::new(vec![(status, body.to_string())]).await;
        let first = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
        assert_eq!(first.answer, answer);
        if matches!(status, 429 | 503) {
            assert_eq!(first.retry_after, Some(7));
        }
        if matches!(answer, PersonNeeded | ConsentNeeded) {
            assert_eq!(first.consent_url.as_deref(), Some(LINK));
        }
        let second = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
        assert_eq!(second.answer, if remembered { NotOffered } else { Fetched });
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.posts.len(), if remembered { 1 } else { 2 });
        for (_, _, body) in calls.posts.values() {
            assert_eq!(body["subject_token"], "own-token");
            assert_eq!(
                body["subject_token_type"],
                "urn:ietf:params:oauth:token-type:access_token"
            );
        }
    }
}

#[tokio::test]
async fn incomplete_answers_and_unsafe_links_never_carry_authority() {
    for body in ["{".to_owned(), "x".repeat(16385), "{}".into(), "[]".into()] {
        let f = Fixture::new(vec![(201, body)]).await;
        let result = ask(&f.auth, &request().subject, Evidence::Identity("assertion")).await;
        assert_eq!(result.answer, FetchAnswer::Unclear);
        assert!(f.store.subject(&request().subject).await.unwrap().is_none());
        f.check_returns(0);
    }
    for link in [
        "http://issuer.example.test",
        "https://user@issuer.example.test/",
        "javascript:alert(1)",
        &format!("https://issuer.example.test/{}", "a".repeat(2048)),
    ] {
        let f = Fixture::new(vec![(
            403,
            json!({"error":"person_required","consent_url":link}).to_string(),
        )])
        .await;
        let first = ask(&f.auth, &request().subject, Evidence::Bearer("own-token")).await;
        assert!(first.consent_url.is_none());
    }
}

use super::AccessCall;
use crate::person_access::Caller;
use axum::{
    body::{to_bytes, Body},
    extract::{MatchedPath, Request},
    response::Response,
    Extension,
};
use tower::ServiceExt as _;

async fn matched(method: &str, template: &str, id: &str) -> AccessCall {
    let path = template.replace("{id}", id).replace("{agent_id}", id);
    let app = Router::new().route(
        template,
        axum::routing::any(|path: MatchedPath| async move { (Extension(path), StatusCode::OK) }),
    );
    let request = || {
        Request::builder()
            .method(method)
            .uri(&path)
            .body(Body::empty())
            .unwrap()
    };
    let response = app.oneshot(request()).await.unwrap();
    let mut input = request();
    input
        .extensions_mut()
        .insert(response.extensions().get::<MatchedPath>().unwrap().clone());
    AccessCall::from_request(&input)
}

#[tokio::test]
async fn exchange_off_keeps_every_existing_route_and_caller_on_the_same_path() {
    use Caller::*;
    for (method, template) in [
        ("POST", "/api/v1/agents"),
        ("POST", "/api/v1/sandboxes"),
        ("POST", "/api/v1/agents/{id}/input"),
        ("POST", "/api/v1/responses"),
        ("POST", "/api/v2/responses"),
        ("POST", "/api/v2/agents/{agent_id}/responses"),
        ("GET", "/api/v1/agent-lifecycle/{id}"),
    ] {
        for (caller, verified) in [
            (Person, "owner"),
            (Agent, "owner"),
            (OwnKey, "owner"),
            (Away, "owner"),
            (Person, "other"),
        ] {
            for state in ["absent", "used", "working"] {
                for status in [404, 405, 403] {
                    let f = Fixture::new(vec![(
                        status,
                        json!({"error":"exchange_not_allowed"}).to_string(),
                    )])
                    .await;
                    if state == "working" {
                        f.sign_in().await;
                    } else if state == "used" {
                        f.store
                            .put_subject(SubjectAuthState::new(
                                request().subject,
                                Authorization::none(),
                                Default::default(),
                                None,
                            ))
                            .await
                            .unwrap();
                    }
                    let before = f.store.subject(&request().subject).await.unwrap();
                    let mut call = matched(method, template, "waiting").await;
                    let acquired = call
                        .acquire(
                            &f.auth,
                            &request(),
                            verified,
                            before.as_ref(),
                            caller,
                            Evidence::Identity("fixture"),
                        )
                        .await;
                    assert!(
                        acquired.is_none()
                            && call.refusal.is_none()
                            && call.first_renewal.is_none(),
                        "{template} {caller:?} {verified} {state} {status}"
                    );
                    let eligible = state != "working"
                        && verified == "owner"
                        && !matches!(caller, OwnKey | Away)
                        && (method != "GET" || caller == Person);
                    assert_eq!(
                        f.calls.lock().unwrap().posts.len(),
                        usize::from(eligible),
                        "{template} {caller:?} {verified} {state} {status}"
                    );
                    let after = f.store.subject(&request().subject).await.unwrap();
                    let snapshot = |row: SubjectAuthState| {
                        (
                            row.subject,
                            row.incarnation,
                            row.revision,
                            row.token_generation,
                            row.tokens,
                            row.authorization,
                            row.access_handle,
                        )
                    };
                    assert_eq!(before.map(snapshot), after.map(snapshot));
                    f.check_returns(0);
                }
            }
        }
    }
}

#[tokio::test]
async fn only_the_exact_waiting_read_asks_and_only_a_closed_account_stops_it() {
    for (method, path, id) in [
        ("GET", "/api/v1/agent-lifecycle/{id}", "other"),
        ("POST", "/api/v1/agent-lifecycle/{id}", "waiting"),
        ("GET", "/api/v1/agent-lifecycle/{id}/repair", "waiting"),
        ("GET", "/api/v1/agents", "waiting"),
        ("GET", "/api/v1/responses", "waiting"),
        (
            "POST",
            "/api/v2/agents/{agent_id}/responses/receipt",
            "waiting",
        ),
        ("POST", "/api/v1/agents/{id}/restart", "waiting"),
        ("GET", "/api/v1/account/quota", "waiting"),
    ] {
        let f = Fixture::new(vec![]).await;
        let mut call = matched(method, path, id).await;
        let row = call
            .acquire(
                &f.auth,
                &request(),
                "owner",
                None,
                Caller::Person,
                Evidence::Identity("fixture"),
            )
            .await;
        assert!(row.is_none() && call.refusal.is_none());
        assert!(f.calls.lock().unwrap().posts.is_empty());
    }
    for (status, code) in [
        (409, "account_inactive"),
        (409, "consent_required"),
        (403, "person_required"),
        (409, "proof_used"),
        (503, "unavailable"),
    ] {
        let f = Fixture::new(vec![(
            status,
            json!({"error":code,"consent_url":LINK}).to_string(),
        )])
        .await;
        let mut call = matched("GET", "/api/v1/agent-lifecycle/{id}", "waiting").await;
        let row = call
            .acquire(
                &f.auth,
                &request(),
                "owner",
                None,
                Caller::Person,
                Evidence::Identity("fixture"),
            )
            .await;
        assert!(row.is_none());
        assert_eq!(call.refusal.is_some(), code == "account_inactive");
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    }
}

fn access_token(services: &[&str], nodes: &[&str], own_resource: bool, generation: u8) -> String {
    let mut resources = BTreeSet::new();
    if own_resource {
        resources.insert(RESOURCE.to_owned());
    }
    for id in services {
        let slug = match *id {
            "first" => "model",
            "mine" | "team" => "repo",
            "other" => "tools",
            id => id,
        };
        resources.insert(format!("{ISSUER}/api/v1/proxy/s/{slug}"));
    }
    let jti = format!(
        "caller.{}.00000000-0000-4000-8000-{generation:012}",
        "a".repeat(64)
    );
    let claims = json!({"token_type":"access","sub":"owner","client_id":"client",
        "scope":"openid profile email roles proxy","jti":jti,"resources":resources,
        "allow_all_services":false,"allowed_service_ids":services,
        "allowed_node_ids":nodes,"allow_all_nodes":false});
    format!(
        "e30.{}.signature",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

fn personal_token() -> String {
    access_token(&[], &[], true, 1)
}

fn renewed_token() -> String {
    access_token(&[], &[], true, 2)
}

#[tokio::test]
async fn both_live_checks_require_the_apps_own_resource_even_with_no_services_or_with_nodes() {
    use crate::auth::{identity, identity_flight::TokenEpoch, oauth_commands};
    let f = Fixture::new(vec![]).await;
    let metadata = f.auth.metadata.read().await;
    let two = ["first", "other"];
    for (services, nodes) in [
        (&[][..], &[][..]),
        (&two[..], &[][..]),
        (&two[..], &["worker-node"][..]),
    ] {
        for own in [true, false] {
            let token = access_token(services, nodes, own, 1);
            let claims = oauth_commands::claims(&token).unwrap();
            assert_eq!(claims["allow_all_nodes"], false);
            assert!(claims.get("cnf").is_none());
            assert!(oauth_commands::requires_resource(&token));
            assert!(!f.auth.permits_oauth_or_key_commands(&token));
            let live = json!({"resource":claims["resources"],"scope":claims["scope"]});
            assert_eq!(
                oauth_commands::provider_allows(&live, Some(RESOURCE), true),
                own
            );
            for profile in [false, true] {
                let evidence = identity::verify_subject_expected(
                    &f.auth,
                    metadata.as_ref().unwrap(),
                    &token,
                    Some("owner"),
                    tokio::time::Instant::now() + Duration::from_secs(5),
                    profile,
                    &TokenEpoch::default(),
                )
                .await
                .unwrap();
                assert_eq!(evidence.subject, request().subject);
                assert!(matches!(
                    evidence.permissions,
                    crate::auth::permissions::PermissionEvidence::Active(_)
                ));
                assert_eq!(evidence.independent_commands, own);
                assert_eq!(evidence.api_expires_at.is_some(), own);
            }
        }
    }
}

async fn submit(app: &Router, path: &str, token: &str, input: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("idempotency-key", input)
        .body(Body::from(input.to_owned()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    read_response(response).await
}

async fn read_response(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16384).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes))),
    )
}

#[tokio::test]
async fn the_person_executes_the_refused_creation_or_message_once_and_the_key_can_do_next_work() {
    for (template, path) in [
        ("/api/v1/agents", "/api/v1/agents"),
        ("/api/v1/agents/{id}/input", "/api/v1/agents/fixture/input"),
    ] {
        let denied = json!({"error":"person_required", "consent_url":LINK}).to_string();
        let f = Fixture::new(vec![
            (403, denied),
            (403, json!({"error":"person_required"}).to_string()),
        ])
        .await;
        let effects = Arc::new(Mutex::new(Vec::<String>::new()));
        let app = Router::new()
            .route(
                template,
                post({
                    let effects = effects.clone();
                    move |Extension(owner): Extension<layer1_public::AuthenticatedSubject>,
                          body: String| async move {
                        assert_eq!(owner.0.as_str(), "owner");
                        effects.lock().unwrap().push(body);
                        StatusCode::ACCEPTED
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ));
        let app = app.layer(Extension(review_reader()));
        let key = "nyxid_ag_fixture-one";
        let original = if template.ends_with("input") {
            "original"
        } else {
            r#"{"name":"original"}"#
        };
        let (status, first) = submit(&app, path, key, original).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{first}");
        assert_eq!(first["code"], "person_required");
        assert_eq!(
            first["consent_url"],
            if template.ends_with("input") {
                MESSAGE_LINK
            } else {
                CREATE_LINK
            }
        );
        assert_eq!(
            first["next_steps"],
            json!(["agree_in_nyxid", "person_makes_this_call"])
        );
        let detail = first["detail"].as_str().unwrap();
        assert!(detail.contains("do not repeat this call with the key"));
        assert_eq!(
            detail.contains("press \"Create\""),
            path == "/api/v1/agents"
        );
        assert_eq!(
            detail.contains("once and to the same Agent"),
            path.ends_with("/input")
        );
        let (status, again) = submit(&app, path, key, original).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{again}");
        assert!(again.get("consent_url").is_none());
        assert_eq!(again["next_steps"], json!(["person_makes_this_call"]));
        assert!(!again["detail"].as_str().unwrap().contains("1."));
        assert_eq!(
            again["detail"].as_str().unwrap().contains("Create"),
            path == "/api/v1/agents"
        );
        assert!(effects.lock().unwrap().is_empty());
        assert!(f.store.subject(&request().subject).await.unwrap().is_none());
        let (status, body) = submit(&app, path, &personal_token(), original).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(
            f.store
                .subject(&request().subject)
                .await
                .unwrap()
                .unwrap()
                .renewal(),
            Renewal::Handle
        );
        assert_eq!(
            submit(&app, path, key, "next").await.0,
            StatusCode::ACCEPTED
        );
        assert_eq!(*effects.lock().unwrap(), [original, "next"]);
        assert_eq!(f.calls.lock().unwrap().posts.len(), 3);
    }
}

#[tokio::test]
async fn a_person_gets_the_exact_consent_link_or_a_retry_without_an_admission() {
    for (status, body, expected) in [
        (
            409,
            json!({"error":"consent_required","consent_url":LINK}),
            409,
        ),
        (429, json!({"error":"slow_down"}), 503),
        (503, json!({"error":"outage"}), 503),
        (400, json!({"error":"unknown"}), 503),
    ] {
        let f = Fixture::new(vec![(status, body.to_string())]).await;
        let mut call = matched("POST", "/api/v1/agents", "waiting").await;
        call.acquire(
            &f.auth,
            &request(),
            "owner",
            None,
            Caller::Person,
            Evidence::Identity("fixture"),
        )
        .await;
        let mut req = review_request("/api/v1/agents", r#"{"name":"Agent"}"#).await;
        let response = call.take_refusal(&f.auth, &mut req).await.unwrap();
        assert_eq!(response.status().as_u16(), expected);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        if expected == 503 {
            assert!(response.headers().contains_key(header::RETRY_AFTER));
        } else {
            let (_, value) = read_response(response).await;
            assert_eq!(value["code"], "consent_required");
            assert_eq!(value["consent_url"], CREATE_LINK);
            assert_eq!(
                value["next_steps"],
                json!(["agree_in_nyxid", "repeat_this_call"])
            );
        }
        assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    }
}

#[derive(Default)]
struct RenewalWakes(Mutex<Vec<SubjectId>>);

#[async_trait::async_trait]
impl crate::auth::SandboxRenewalWake for RenewalWakes {
    async fn wake_sandbox_renewals(
        &self,
        owner: &SubjectId,
    ) -> Result<(), layer2_core::StoreError> {
        self.0.lock().unwrap().push(owner.clone());
        Ok(())
    }
}

#[tokio::test]
async fn a_waiting_poll_publishes_before_waking_both_discovery_paths_once() {
    let mut f = Fixture::new(vec![]).await;
    let renewals = Arc::new(RenewalWakes::default());
    Arc::get_mut(&mut f.auth).unwrap().sandbox_renewal_wake = Some(renewals.clone());
    let mut caller = request();
    caller.delegated_credential = Some(personal_token());
    for first in [true, false] {
        let mut call = matched("GET", "/api/v1/agent-lifecycle/{id}", "waiting").await;
        call.bearer(&f.auth, &caller, &caller.subject)
            .await
            .unwrap();
        assert!(call.refusal.is_none());
        assert_eq!(call.first_renewal.is_some(), first);
        let row = f.store.subject(&caller.subject).await.unwrap().unwrap();
        assert_eq!(row.renewal(), Renewal::Handle);
        assert_eq!(
            *f.observed.access_wakes.lock().unwrap(),
            [caller.subject.clone()]
        );
        assert_eq!(*renewals.0.lock().unwrap(), [caller.subject.clone()]);
    }
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn a_definitely_refused_insert_returns_the_unused_binding_even_if_the_row_is_absent() {
    let f = Fixture::new(vec![]).await;
    let fetched = f.fetch().await;
    f.observed
        .refuse_subject_insert
        .store(true, Ordering::SeqCst);
    assert!(f
        .auth
        .publish_access(&request(), None, fetched)
        .await
        .is_err());
    assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    assert!(f.observed.access_wakes.lock().unwrap().is_empty());
    f.check_returns(1);
}

async fn expire(f: &Fixture) -> SubjectAuthState {
    let mut row = f.store.subject(&request().subject).await.unwrap().unwrap();
    row.tokens.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    f.store.put_subject(row.clone()).await.unwrap();
    row
}

#[tokio::test]
async fn a_reader_adopts_a_due_handle_between_renewals_and_finishes_the_handover() {
    use crate::person_access::StoredAccess;
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    assert_eq!(
        f.auth.retirement_access(&owner).await,
        Some(StoredAccess::Absent)
    );
    f.auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let mut reader = expire(&f).await;
    f.sign_in().await;
    let mut between = expire(&f).await;
    between.tokens.as_mut().unwrap().refresh_token = None;
    between.revision += 1;
    between.token_generation += 1;
    f.store.put_subject(between.clone()).await.unwrap();
    assert_eq!(
        f.auth.retirement_access(&owner).await,
        Some(StoredAccess::Working)
    );
    crate::auth::refresh::refresh_if_needed(&f.auth, &mut reader)
        .await
        .unwrap();
    assert_eq!(reader.incarnation, between.incarnation);
    assert_eq!(reader.token_generation, between.token_generation + 1);
    assert!(reader.usable_tokens(SystemTime::now()).is_some());
    let mut used = expire(&f).await;
    used.access_handle = None;
    f.store.put_subject(used.clone()).await.unwrap();
    assert_eq!(
        f.auth.retirement_access(&owner).await,
        Some(StoredAccess::UsedUp)
    );
    used.refresh_lease = Some(crate::SubjectRefreshLease {
        holder: "active".to_owned(),
        expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(4_102_444_800),
    });
    f.store.put_subject(used).await.unwrap();
    assert_eq!(f.auth.retirement_access(&owner).await, None);
    f.observed.fail_subject_read.store(true, Ordering::SeqCst);
    assert_eq!(f.auth.retirement_access(&owner).await, None);
}

#[tokio::test]
async fn a_worker_can_keep_using_the_lost_acknowledgement_binding_after_browser_sign_in_ends() {
    let f = Fixture::new(vec![]).await;
    let fetched = f.fetch().await;
    let handle = fetched.handle.clone();
    f.observed.lose_subject_ack.store(true, Ordering::SeqCst);
    f.auth
        .publish_access(&request(), None, fetched)
        .await
        .unwrap();
    let mut row = expire(&f).await;
    crate::auth::refresh::refresh_if_needed(&f.auth, &mut row)
        .await
        .unwrap();
    assert_eq!(row.tokens.unwrap().access_token.expose(), renewed_token());
    f.sign_in().await;
    let mut signed_in = expire(&f).await;
    assert_eq!(signed_in.renewal(), Renewal::SignIn);
    assert_eq!(signed_in.access_handle.as_ref(), Some(&handle));
    let incarnation = signed_in.incarnation.clone();
    crate::auth::refresh::refresh_if_needed(&f.auth, &mut signed_in)
        .await
        .unwrap();
    assert_eq!(signed_in.incarnation, incarnation);
    assert_eq!(signed_in.renewal(), Renewal::Handle);
    assert_eq!(signed_in.access_handle, Some(handle));
    assert_eq!(
        signed_in.tokens.unwrap().access_token.expose(),
        renewed_token()
    );
    f.check_returns(0);
}

#[tokio::test]
async fn after_a_late_insert_and_restart_an_ended_unused_handle_can_be_replaced() {
    let f = Fixture::new(vec![]).await;
    let fetched = f.fetch().await;
    f.observed
        .defer_subject_insert
        .store(true, Ordering::SeqCst);
    assert!(f
        .auth
        .publish_access(&request(), None, fetched)
        .await
        .is_err());
    let pending = f.observed.pending_subject.lock().unwrap().take().unwrap();
    f.store.insert_subject(pending).await.unwrap();
    f.check_returns(0);
    f.calls.lock().unwrap().end_handle = true;
    let old = expire(&f).await;
    let restarted = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: ISSUER.into(),
            client_id: "client".into(),
            client_secret: "fixture".into(),
            public_url: "https://client.example.test".into(),
        },
        None,
        f.store.clone(),
    )
    .with_internal_base_url(f.auth.internal_base_url.as_deref());
    *restarted.metadata.write().await = f.auth.metadata.read().await.clone();
    assert!(!restarted.key_access_offered());
    assert_eq!(
        restarted.probe_key_access().await,
        crate::access_gap::BindingOffer::Offered
    );
    let mut call = matched("POST", "/api/v1/agents", "owner").await;
    let mut caller = request();
    caller.delegated_credential = Some(personal_token());
    call.bearer(&restarted, &caller, &caller.subject)
        .await
        .unwrap();
    assert!(call.refusal.is_none());
    let new = f.store.subject(&caller.subject).await.unwrap().unwrap();
    assert_eq!(new.renewal(), Renewal::Handle);
    assert!(new.usable_tokens(SystemTime::now()).is_some());
    assert_ne!(new.access_handle, old.access_handle);
    assert_eq!(f.calls.lock().unwrap().posts.len(), 2);
    f.check_returns(0);
}

fn erasing(owner: &SubjectId) -> layer2_core::account_deletion::AccountDeletion {
    use layer2_core::account_deletion::{AccountDeletion, AccountDeletionId};
    AccountDeletion::request(
        AccountDeletionId::generate(),
        owner.clone(),
        &layer2_core::now_rfc3339(),
    )
    .unwrap()
}

#[tokio::test]
async fn erasure_returns_only_the_selected_owners_binding_even_beside_a_sign_in() {
    let f = Fixture::new(vec![]).await;
    let fetched = f.fetch().await;
    f.auth
        .publish_access(&request(), None, fetched)
        .await
        .unwrap();
    f.sign_in().await;
    f.auth
        .return_access_for_erasure(&erasing(&SubjectId::new("different-owner")))
        .await
        .unwrap();
    f.check_returns(0);
    f.auth
        .return_access_for_erasure(&erasing(&request().subject))
        .await
        .unwrap();
    f.check_returns(1);
}

#[tokio::test]
async fn erasure_retries_a_local_read_but_finishes_after_a_failed_delete() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    f.auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    f.observed.fail_subject_read.store(true, Ordering::SeqCst);
    assert!(f
        .auth
        .return_access_for_erasure(&erasing(&owner))
        .await
        .is_err());
    f.check_returns(0);
    f.observed.fail_subject_read.store(false, Ordering::SeqCst);
    f.calls.lock().unwrap().fail_return = true;
    f.auth
        .return_access_for_erasure(&erasing(&owner))
        .await
        .unwrap();
    f.check_returns(1);
}

#[tokio::test]
async fn erasure_can_finish_without_a_handle_or_with_an_undecodable_signing_key() {
    let f = Fixture::new(vec![]).await;
    let owner = request().subject;
    f.sign_in().await;
    f.auth
        .return_access_for_erasure(&erasing(&owner))
        .await
        .unwrap();
    let mut row = f.store.subject(&owner).await.unwrap().unwrap();
    row.access_handle = Some(f.fetch().await.handle);
    row.access_handle.as_mut().unwrap().signing_key = SecretValue::new("invalid".into());
    f.store.put_subject(row).await.unwrap();
    f.auth
        .return_access_for_erasure(&erasing(&owner))
        .await
        .unwrap();
    f.check_returns(0);
}

#[tokio::test]
async fn a_crossed_subject_cannot_supply_a_handle_to_a_browser_sign_in() {
    let f = Fixture::new(vec![]).await;
    let original = f
        .auth
        .publish_access(&request(), None, f.fetch().await)
        .await
        .unwrap();
    let mut crossed = ObservedAuthStore::new(f.store.clone(), Duration::ZERO);
    crossed.wrong_subject = true;
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
        Arc::new(crossed),
    );
    let result = auth
        .store_sign_in(
            request().subject,
            original.tokens.clone().unwrap(),
            Authorization::none(),
            Default::default(),
        )
        .await;
    assert!(matches!(result, Err(layer2_core::StoreError::Malformed(_))));
    let row = f.store.subject(&request().subject).await.unwrap().unwrap();
    assert_eq!(row.incarnation, original.incarnation);
    assert_eq!(row.access_handle, original.access_handle);
    f.check_returns(0);
}

#[tokio::test]
async fn a_closed_account_refuses_the_owners_waiting_read_before_fetch() {
    use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
    struct Closed;
    #[async_trait::async_trait]
    impl AccountStanding for Closed {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            assert_eq!(*subject, request().subject);
            Ok(true)
        }
    }
    let mut f = Fixture::new(vec![]).await;
    Arc::get_mut(&mut f.auth).unwrap().standing = Arc::new(Closed);
    let mut call = matched("GET", "/api/v1/agent-lifecycle/{id}", "waiting").await;
    assert!(call
        .acquire(
            &f.auth,
            &request(),
            "owner",
            None,
            Caller::Person,
            Evidence::Identity("fixture")
        )
        .await
        .is_none());
    assert_eq!(
        read_response(call.refusal.unwrap()).await,
        read_response(f.auth.deletion_problem()).await
    );
    assert!(f.calls.lock().unwrap().posts.is_empty());
}

#[tokio::test]
async fn another_row_cannot_settle_an_unresolved_first_insert() {
    let f = Fixture::new(vec![]).await;
    let first = f.fetch().await;
    f.sign_in().await;
    f.observed
        .defer_subject_insert
        .store(true, Ordering::SeqCst);
    assert!(f
        .auth
        .publish_access(&request(), None, first)
        .await
        .is_err());
    assert!(f.observed.pending_subject.lock().unwrap().is_some());
    f.check_returns(0);
    let refused = f.fetch().await;
    let id = refused.handle.binding_id.expose().to_owned();
    f.observed
        .refuse_subject_insert
        .store(true, Ordering::SeqCst);
    let winner = f
        .auth
        .publish_access(&request(), None, refused)
        .await
        .unwrap();
    assert_eq!(winner.renewal(), Renewal::SignIn);
    f.check_returns(1);
    assert_eq!(f.calls.lock().unwrap().returns[0].0, id);
}

#[tokio::test]
async fn new_sandboxes_name_only_missing_live_connections_then_accept_widened_consent() {
    use layer2_core::ServiceId;
    let token = |allowed: &[&str]| access_token(allowed, &[], true, 3);
    let f = Fixture::new(vec![]).await;
    let mut access = f.fetch().await;
    access.tokens.access_token = SecretValue::new(token(&["first", "team", "other"]));
    let owner = request().subject;
    f.auth
        .publish_access(&request(), None, access)
        .await
        .unwrap();
    f.calls.lock().unwrap().renewed = Some(token(&["first", "team", "other"]));
    let services = ["repo", "tools", "model", "mine"].map(ServiceId::new);
    for _ in 0..2 {
        let response = f
            .auth
            .review_handle_services(&owner, &f.issuer, &services)
            .await
            .unwrap();
        let (status, body) = read_response(response).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], "service_not_allowed");
        assert_eq!(body["services"], json!(["repo"]));
        assert_eq!(body["detail"],"You have not allowed CMA to use these services: repo. Open the link, tick them and make this call again, or make the call without them.");
        assert_eq!(
            body["consent_url"],
            "https://issuer.example.test/oauth-consent?app=client&service=repo"
        );
        assert_eq!(
            body["next_steps"],
            json!(["allow_these_services", "repeat_this_call"])
        );
    }
    for name in ["view", "disabled", "absent", "model"] {
        assert!(f
            .auth
            .review_handle_services(&owner, &f.issuer, &[ServiceId::new(name)])
            .await
            .is_none());
    }
    f.calls.lock().unwrap().renewed = Some(token(&["mine", "other", "first"]));
    assert!(f
        .auth
        .review_handle_services(&owner, &f.issuer, &services)
        .await
        .is_none());
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
    f.check_returns(0);
}

use layer1_public::rest::personal_services::{ServiceReview, Target};
use layer2_core::ServiceId;
const CREATE_LINK: &str =
    "https://issuer.example.test/oauth-consent?app=client&service=model&service=tools";
const MESSAGE_LINK: &str =
    "https://issuer.example.test/oauth-consent?app=client&service=repo&service=tools";

struct ReviewReader;
fn review_reader() -> Arc<dyn ServiceReview> {
    Arc::new(ReviewReader)
}

#[async_trait::async_trait]
impl ServiceReview for ReviewReader {
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        assert_eq!(owner.as_str(), "owner");
        let mut result = vec![ServiceId::new("tools")];
        match target {
            Target::Create(request) => {
                result.push(ServiceId::new("model"));
                if let Some(p) = &request.profile {
                    result.extend(p.permissions.services.iter().cloned().map(ServiceId::new));
                }
            }
            Target::Message(id) => {
                match id.as_str() {
                    "unmanaged" => return Some(Vec::new()),
                    "unknown" => return None,
                    id => assert_eq!(id, "fixture"),
                }
                result.push(ServiceId::new("repo"));
            }
            Target::Sandbox(id, rev) => {
                assert_eq!((id, rev), ("profile", 2));
                result.push(ServiceId::new("model"));
            }
        }
        Some(result)
    }
    async fn refusal(&self, _: &SubjectId, _: Target<'_>) -> Option<Response> {
        panic!("no handle")
    }
}

async fn review_request(path: &str, body: &str) -> Request {
    let matched = Router::new()
        .route(
            path,
            post(|path: MatchedPath| async move { (Extension(path), StatusCode::OK) }),
        )
        .oneshot(Request::post(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let mut req = Request::post(path)
        .body(Body::from(body.to_owned()))
        .unwrap();
    req.extensions_mut()
        .insert(matched.extensions().get::<MatchedPath>().unwrap().clone());
    req.extensions_mut().insert(review_reader());
    req
}

#[tokio::test]
async fn refused_submissions_use_the_actual_target_for_person_and_key_without_admission() {
    let app_link = "https://issuer.example.test/oauth-consent?app=client";
    let creation =
        r#"{"name":"Agent","profile":{"permissions":{"services":["tools","a+b","model","a+b"]}}}"#;
    let expected = format!("{app_link}&service=a%2Bb&service=model&service=tools");
    for (template, body, want) in [
        ("/api/v1/agents", creation, expected.as_str()),
        (
            "/api/v1/sandboxes",
            r#"{"sandbox_profile":{"id":"profile","revision":2}}"#,
            CREATE_LINK,
        ),
        ("/api/v1/agents/{id}/input", "message", MESSAGE_LINK),
        (
            "/api/v1/responses",
            r#"{"conversation":"fixture"}"#,
            MESSAGE_LINK,
        ),
        (
            "/api/v2/agents/{agent_id}/responses",
            "message",
            MESSAGE_LINK,
        ),
        (
            "/api/v2/responses",
            r#"{"conversation":{"id":"fixture"}}"#,
            MESSAGE_LINK,
        ),
    ] {
        let path = template
            .replace("{id}", "fixture")
            .replace("{agent_id}", "fixture");
        for (token, status, code) in [
            (personal_token(), 409, "consent_required"),
            ("nyxid_ag_fixture-one".to_owned(), 403, "person_required"),
        ] {
            let f = Fixture::new(vec![(
                status,
                json!({"error":code,"consent_url":app_link}).to_string(),
            )])
            .await;
            let app = Router::new()
                .route(template, post(|| async { StatusCode::ACCEPTED }))
                .layer(axum::middleware::from_fn_with_state(
                    f.auth.clone(),
                    crate::auth::attach_subject,
                ))
                .layer(Extension(review_reader()));
            let (got, value) = submit(&app, &path, &token, body).await;
            assert_eq!(got.as_u16(), status, "{template} {value}");
            assert_eq!(value["code"], code);
            assert_eq!(value["consent_url"], want, "{template}");
            assert!(f.store.subject(&request().subject).await.unwrap().is_none());
        }
    }
}

#[tokio::test]
async fn above_forty_the_response_lists_every_service_without_a_partial_link() {
    use crate::person_access::Operation;
    let mut slugs: BTreeSet<_> = (0..40).map(|n| format!("tool-{n:02}")).collect();
    assert!(super::services::named_link(LINK, &slugs).is_some());
    slugs.insert("tool-40".to_owned());
    let link = super::services::named_link(LINK, &slugs);
    assert!(link.is_none());
    for response in [
        super::problem::consent(
            Operation::Create,
            crate::person_access::AfterFetch::AskConsent,
            None,
            &slugs,
        ),
        super::problem::services(&slugs, link),
    ] {
        let (status, body) = read_response(response).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.get("consent_url").is_none());
        assert_eq!(body["services"], json!(slugs));
    }
}

#[tokio::test]
async fn consent_press_allows_the_next_personal_submission_within_one_second() {
    for (token, status, code) in [
        (personal_token(), 409, "consent_required"),
        ("nyxid_ag_fixture-one".to_owned(), 403, "person_required"),
    ] {
        let f = Fixture::new(vec![(
            status,
            json!({"error":code,"consent_url":LINK}).to_string(),
        )])
        .await;
        let path = "/api/v1/agents";
        let app = Router::new()
            .route(path, post(|| async { StatusCode::ACCEPTED }))
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ))
            .layer(Extension(review_reader()));
        let body = r#"{"name":"Agent"}"#;
        let (first, reply) = submit(&app, path, &token, body).await;
        assert_eq!(first.as_u16(), status);
        assert_eq!(reply["code"], code);
        let (next, _) = tokio::time::timeout(
            Duration::from_secs(1),
            submit(&app, path, &personal_token(), body),
        )
        .await
        .unwrap();
        assert_eq!(next, StatusCode::ACCEPTED);
        assert_eq!(f.calls.lock().unwrap().posts.len(), 2);
        assert_eq!(
            f.store
                .subject(&request().subject)
                .await
                .unwrap()
                .unwrap()
                .renewal(),
            Renewal::Handle
        );
    }
}

#[tokio::test]
async fn a_refusal_in_flight_uses_the_access_published_since_the_opening_read() {
    for (caller, status, code) in [
        (Caller::Person, 409, "consent_required"),
        (Caller::Agent, 403, "person_required"),
    ] {
        let f = Fixture::new(vec![
            (201, success("winner").to_string()),
            (status, json!({"error":code,"consent_url":LINK}).to_string()),
        ])
        .await;
        let opening = f.store.subject(&request().subject).await.unwrap();
        let winner = f
            .auth
            .publish_access(&request(), None, f.fetch().await)
            .await
            .unwrap();
        let mut call = matched("POST", "/api/v1/agents", "fixture").await;
        let resolved = call
            .acquire(
                &f.auth,
                &request(),
                "owner",
                opening.as_ref(),
                caller,
                Evidence::Identity("earlier"),
            )
            .await
            .unwrap();
        assert_eq!(resolved.incarnation, winner.incarnation);
        assert_eq!(resolved.tokens, winner.tokens);
        assert_eq!(resolved.access_handle, winner.access_handle);
        assert!(!call.refused() && call.first_renewal.is_none());
        assert_eq!(f.calls.lock().unwrap().posts.len(), 2);
    }
}

fn assertion(jti: &str, session: Option<&str>) -> String {
    let at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut claims = json!({"sub":"owner","iss":ISSUER,"aud":"https://client.example.test",
        "iat":at,"exp":at+60,"jti":jti,"nyx_service_id":"service",
        "principal_kind":"person","permissions":["cma:sandbox:use","cma:agent:write"]});
    if let Some(reference) = session {
        claims["owner_session"] = json!(reference);
    }
    crate::auth::nyxid_proxy::jwt::Signer::primary().token(&claims, "test-key")
}

async fn signed_post(
    app: &Router,
    path: &str,
    token: &str,
    body: &'static str,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(path)
        .header(crate::auth::nyxid_proxy::HEADER, token)
        .body(Body::from(body))
        .unwrap();
    read_response(app.clone().oneshot(req).await.unwrap()).await
}

#[tokio::test]
async fn a_signed_job_without_a_session_reaches_creation_without_requesting_a_binding() {
    let f = Fixture::configured(
        vec![(
            409,
            json!({"error":"consent_required","consent_url":LINK}).to_string(),
        )],
        true,
    )
    .await;
    let path = "/api/v1/agents";
    let app = Router::new()
        .route(
            path,
            post(
                |Extension(owner): Extension<layer1_public::AuthenticatedSubject>| async move {
                    assert_eq!(owner.0.as_str(), "owner");
                    StatusCode::ACCEPTED
                },
            ),
        )
        .layer(axum::middleware::from_fn_with_state(
            f.auth.clone(),
            crate::auth::attach_subject,
        ))
        .layer(Extension(review_reader()));
    let body = r#"{"name":"Agent"}"#;
    let (status, answer) = signed_post(&app, path, &assertion("job", None), body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    assert!(f.calls.lock().unwrap().posts.is_empty());
    let (status, answer) =
        signed_post(&app, path, &assertion("person", Some("session")), body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "consent_required");
    assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
}

fn agent_assertion(jti: &str) -> String {
    let at = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    crate::auth::nyxid_proxy::jwt::Signer::primary().token(
        &json!({
            "sub":"owner", "iss":ISSUER,"aud":"https://client.example.test",
            "iat":at,"exp":at+60,"jti":jti,"nyx_service_id":"service",
            "principal_kind":"agent","owner_sub":"owner","api_key_id":"caller-key",
            "permissions":["cma:sandbox:use","cma:agent:write"]
        }),
        "test-key",
    )
}

#[tokio::test]
async fn a_signed_agent_without_a_turn_gets_the_person_step_unless_exchange_is_off() {
    use std::sync::atomic::AtomicUsize;
    for code in ["person_required", "exchange_not_allowed"] {
        let f = Fixture::configured(
            vec![(403, json!({"error":code,"consent_url":LINK}).to_string())],
            true,
        )
        .await;
        let admissions = Arc::new(AtomicUsize::new(0));
        let count = admissions.clone();
        let path = "/api/v1/agents";
        let app = Router::new()
            .route(
                path,
                post(move || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    StatusCode::ACCEPTED
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                f.auth.clone(),
                crate::auth::attach_subject,
            ))
            .layer(Extension(review_reader()));
        let body = r#"{"name":"Agent"}"#;
        let (status, answer) = signed_post(&app, path, &agent_assertion("agent-one"), body).await;
        if code == "person_required" {
            assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
            assert_eq!(answer["code"], code);
            assert_eq!(answer["consent_url"], CREATE_LINK);
            assert_eq!(
                answer["next_steps"],
                json!(["agree_in_nyxid", "person_makes_this_call"])
            );
            assert_eq!(admissions.load(Ordering::SeqCst), 0);
        } else {
            assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
            let (status, answer) =
                signed_post(&app, path, &agent_assertion("agent-two"), body).await;
            assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
            assert_eq!(admissions.load(Ordering::SeqCst), 2);
        }
        assert_eq!(f.calls.lock().unwrap().posts.len(), 1);
        assert!(f.store.subject(&request().subject).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn existing_keys_keep_their_services_after_consent_narrows() {
    use layer1_public::rest::personal_services::{HandleOwner, Review};
    use layer2_core::AgentId;
    let f = Fixture::new(vec![]).await;
    let mut access = f.fetch().await;
    // The access grants no services. The running Sandbox key already has repo and tools.
    access.tokens.access_token = SecretValue::new(personal_token());
    f.auth
        .publish_access(&request(), None, access)
        .await
        .unwrap();
    for (template, body) in [
        ("/api/v1/agents/{id}/input", r#"{"text":"hello"}"#),
        (
            "/api/v1/responses",
            r#"{"conversation":"fixture","input":"hello"}"#,
        ),
        (
            "/api/v2/responses",
            r#"{"conversation":"fixture","input":"hello"}"#,
        ),
        (
            "/api/v2/agents/{agent_id}/responses",
            r#"{"input":"hello"}"#,
        ),
        (
            "/api/v1/agents",
            r#"{"name":"Second","sandbox_id":"existing"}"#,
        ),
        (
            "/api/v1/agents",
            r#"{"name":"Second","workspace_id":"existing"}"#,
        ),
    ] {
        let app =
            Router::new()
                .route(
                    template,
                    post(
                        move |review: Review,
                              owner: Option<Extension<HandleOwner>>,
                              body: String| async move {
                            if template == "/api/v1/agents" {
                                assert!(owner.is_some());
                                let request = serde_json::from_str(&body).unwrap();
                                assert!(review.check(Target::Create(&request)).await.is_none());
                            } else {
                                assert!(owner.is_none());
                                assert!(review
                                    .check(Target::Message(&AgentId("fixture".into())))
                                    .await
                                    .is_none());
                            }
                            StatusCode::ACCEPTED
                        },
                    ),
                )
                .layer(axum::middleware::from_fn_with_state(
                    f.auth.clone(),
                    crate::auth::attach_subject,
                ))
                .layer(Extension(review_reader()));
        let path = template
            .replace("{id}", "fixture")
            .replace("{agent_id}", "fixture");
        let (status, answer) = submit(&app, &path, &personal_token(), body).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{template} {answer}");
    }
    let calls = f.calls.lock().unwrap();
    assert_eq!(calls.service_reads, 0);
    assert_eq!(calls.posts.len(), 1);
}
