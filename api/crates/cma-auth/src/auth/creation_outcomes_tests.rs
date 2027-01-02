use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::{body::Body, http::Request, routing::post, Extension, Json, Router};
use layer1_public::rest::creation_outcomes::{AuthorizedLookup, LOOKUP_PATH};
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use serde_json::json;
use tower::ServiceExt;

use super::*;
use crate::auth::{middleware, persistence, profile::Profile};

#[derive(Default)]
struct Standing {
    erasing: AtomicBool,
    reads: AtomicUsize,
    final_read: Option<StandingGate>,
}

#[derive(Default)]
struct StandingGate {
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        let read = self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = self.final_read.as_ref().filter(|_| read == 1) {
            gate.reached.notify_one();
            gate.release.notified().await;
        }
        Ok(self.erasing.load(Ordering::SeqCst))
    }
}

struct Provider {
    revoked: AtomicBool,
    reduced: AtomicBool,
    server: tokio::task::AbortHandle,
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn owner_auth(standing: Arc<Standing>) -> (Arc<AuthState>, SubjectId, Arc<Provider>) {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = tokio::sync::oneshot::channel::<Router>();
    let task = tokio::spawn(async move {
        axum::serve(listener, receiver.await.unwrap())
            .await
            .unwrap()
    });
    let provider = Arc::new(Provider {
        revoked: AtomicBool::new(false),
        reduced: AtomicBool::new(false),
        server: task.abort_handle(),
    });
    let configuration = json!({
        "authorization_endpoint": format!("{base}/authorize"), "token_endpoint": format!("{base}/token"),
        "userinfo_endpoint": format!("{base}/userinfo"), "introspection_endpoint": format!("{base}/introspect"),
    });
    let state = Arc::downgrade(&provider);
    sender.send(Router::new()
        .route("/.well-known/openid-configuration", axum::routing::get(move || async move { Json(configuration) }))
        .route("/userinfo", axum::routing::get(|| async { Json(json!({"sub":"fixture-owner", "permissions":["cma:sandbox:use"]})) }))
        .route("/introspect", post(move || async move {
            let provider = state.upgrade().unwrap();
            let permissions = if provider.reduced.load(Ordering::SeqCst) { vec![] } else { vec!["cma:sandbox:use"] };
            Json(json!({"active":!provider.revoked.load(Ordering::SeqCst), "sub":"fixture-owner", "permissions":permissions}))
        }))).unwrap();
    let owner = SubjectId::new("fixture-owner");
    let store = Arc::new(persistence::MemoryAuthStore::default());
    let mode = AuthMode::Provider {
        base_url: base,
        client_id: "fixture-app".into(),
        client_secret: String::new(),
        public_url: "https://cma.example.test".into(),
    };
    store
        .put_subject(persistence::SubjectAuthState::new(
            owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
            Profile::default(),
            Some(persistence::DurableSubjectTokens {
                access_token: persistence::SecretValue::new(uuid::Uuid::new_v4().to_string()),
                refresh_token: None,
                expires_at: SystemTime::now() + Duration::from_secs(600),
            }),
        ))
        .await
        .unwrap();
    let auth = AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        mode,
        None,
        store,
    )
    .with_account_standing(standing)
    .with_creation_outcomes_enabled(true);
    (auth, owner, provider)
}

fn router(auth: Arc<AuthState>, standing: Arc<Standing>) -> Router {
    let store = auth.store.clone();
    Router::new()
        .route(
            LOOKUP_PATH,
            post(
                move |Extension(owner): Extension<AuthorizedLookup>, request: Request<Body>| {
                    let standing = standing.clone();
                    let store = store.clone();
                    async move {
                        if request.headers().contains_key("x-fixture-erase") {
                            standing.erasing.store(true, Ordering::SeqCst);
                        }
                        if request.headers().contains_key("x-fixture-rotate") {
                            let mut replacement = store.subject(&owner.0).await.unwrap().unwrap();
                            let revision = replacement.revision;
                            let incarnation = replacement.incarnation.clone();
                            replacement.revision += 1;
                            replacement.token_generation += 1;
                            replacement.tokens.as_mut().unwrap().access_token =
                                persistence::SecretValue::new(uuid::Uuid::new_v4().to_string());
                            assert!(store
                                .replace_subject(&incarnation, revision, replacement)
                                .await
                                .unwrap());
                        }
                        let status = if request.headers().contains_key("x-fixture-conflict") {
                            StatusCode::CONFLICT
                        } else {
                            StatusCode::OK
                        };
                        let proof = json!({"proof_id":"fixture-proof", "subject":owner.0.as_str()});
                        (status, Json(proof))
                    }
                },
            ),
        )
        .layer(axum::middleware::from_fn_with_state(
            auth,
            middleware::attach_subject,
        ))
}

#[test]
fn creation_refusals_preserve_http_status() {
    assert_eq!(
        StatusCode::from(LookupRefusal::Unauthorized),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        StatusCode::from(LookupRefusal::Forbidden),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        StatusCode::from(LookupRefusal::Unavailable),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn rejected_credentials_never_fall_back_to_a_live_browser_login() {
    let standing = Arc::new(Standing::default());
    let (auth, owner, _provider) = owner_auth(standing.clone()).await;
    let session = auth.issue_browser_login(owner).await.unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "cookie",
        format!("{AUTH_COOKIE}={session}").parse().unwrap(),
    );
    assert!(auth.creation_reader(&headers).await.is_ok());

    headers.insert(AUTHORIZATION, "Bearer ordinary".parse().unwrap());
    assert_eq!(
        auth.creation_reader(&headers).await.err(),
        Some(StatusCode::FORBIDDEN)
    );
    headers.insert(nyxid_proxy::HEADER, "invalid".parse().unwrap());
    assert_eq!(
        auth.creation_reader(&headers).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(standing.reads.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn browser_owner_is_required_at_entry_and_before_releasing_evidence() {
    let standing = Arc::new(Standing::default());
    let (auth, owner, _provider) = owner_auth(standing.clone()).await;
    let session = auth.issue_browser_login(owner).await.unwrap();
    let app = router(auth.clone(), standing.clone());
    let request = || Request::post(LOOKUP_PATH);
    let cookie = || format!("{AUTH_COOKIE}={session}");
    for (request, expected) in [
        (request(), StatusCode::UNAUTHORIZED),
        (request().header("cookie", cookie()), StatusCode::OK),
        (
            request()
                .header("cookie", cookie())
                .header("x-fixture-erase", "true"),
            StatusCode::FORBIDDEN,
        ),
        (request().header("cookie", cookie()), StatusCode::FORBIDDEN),
    ] {
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    standing.erasing.store(false, Ordering::SeqCst);
    auth.revoke_browser_login(&session).await.unwrap();
    let response = app
        .oneshot(
            request()
                .header("cookie", cookie())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

const ISSUER: &str = "https://nyx.example.test";
const AUDIENCE: &str = "https://cma.example.test";
const SERVICE: &str = "fixture-cma-service";

/// Let this fixture accept the statements of the returned signer.
async fn trust_statements(
    auth: &mut Arc<AuthState>,
) -> (&'static jwt::Signer, tokio::task::AbortHandle) {
    let signer = jwt::Signer::primary();
    let jwks = json!({"keys":[signer.key("fixture-key")]});
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let jwks = Router::new().route(
            "/jwks",
            axum::routing::get(move || async move { Json(jwks) }),
        );
        axum::serve(listener, jwks).await.unwrap();
    });
    Arc::get_mut(auth).unwrap().identity_proxy = Some(
        jwt::Verifier::new(jwt::Config {
            issuer: ISSUER.into(),
            audience: AUDIENCE.into(),
            service_id: SERVICE.into(),
            jwks_url: format!("http://{address}/jwks"),
        })
        .unwrap(),
    );
    (signer, server.abort_handle())
}

#[tokio::test]
async fn a_signed_statement_answers_for_a_person_without_a_stored_sign_in() {
    let standing = Arc::new(Standing::default());
    let (mut auth, owner, _provider) = owner_auth(standing.clone()).await;
    let (signer, server) = trust_statements(&mut auth).await;
    let app = router(auth.clone(), standing.clone());
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let signed = |caller: serde_json::Value, permissions: &[&str], header: Option<&str>| {
        let mut claims = json!({"iss":ISSUER,"aud":AUDIENCE,"jti":uuid::Uuid::new_v4().to_string(),
            "iat":now,"exp":now+60,"nyx_service_id":SERVICE,"permissions":permissions});
        for (name, value) in caller.as_object().unwrap() {
            claims[name] = value.clone();
        }
        let mut request =
            Request::post(LOOKUP_PATH).header(jwt::HEADER, signer.token(&claims, "fixture-key"));
        if let Some(header) = header {
            request = request.header(header, "true");
        }
        let app = app.clone();
        async move {
            let response = app
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 2048)
                .await
                .unwrap();
            (status, String::from_utf8(body.to_vec()).unwrap())
        }
    };
    let ask = |subject: &str, permissions: &[&str], header: Option<&str>| {
        signed(
            json!({"sub":subject, "principal_kind":"person"}),
            permissions,
            header,
        )
    };
    const USE: &[&str] = &["cma:sandbox:use"];

    let (status, body) = ask("fixture-visitor", USE, None).await;
    assert_eq!(status, StatusCode::OK);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["subject"], "fixture-visitor");
    assert!(auth
        .store
        .subject(&SubjectId::new("fixture-visitor"))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        ask("fixture-visitor", &[], None).await.0,
        StatusCode::FORBIDDEN
    );

    // Only a person answers without a stored sign-in. Every other caller needs the owner's.
    for caller in [
        json!({"principal_kind":"agent", "api_key_id":"fixture-key", "owner_sub":"SUBJECT"}),
        json!({"principal_kind":"agent"}),
        json!({"principal_kind":"service_account"}),
        json!({}),
        json!({"principal_kind":"person", "owner_sub":"fixture-other"}),
        json!({"principal_kind":"person", "org_id":"fixture-organization"}),
    ] {
        for (subject, expected) in [
            ("fixture-visitor", StatusCode::FORBIDDEN),
            ("fixture-owner", StatusCode::OK),
        ] {
            let mut caller = caller.clone();
            caller["sub"] = json!(subject);
            if caller["owner_sub"] == "SUBJECT" {
                caller["owner_sub"] = json!(subject);
            }
            let (status, body) = signed(caller.clone(), USE, None).await;
            assert_eq!(status, expected, "{caller}");
            assert_eq!(body.contains("fixture-proof"), expected == StatusCode::OK);
        }
    }

    // A stored sign-in still answers for itself, also when it has to be renewed first.
    let mut used_up = auth.store.subject(&owner).await.unwrap().unwrap();
    let (revision, incarnation) = (used_up.revision, used_up.incarnation.clone());
    used_up.revision += 1;
    used_up.token_generation += 1;
    used_up.tokens.as_mut().unwrap().expires_at = SystemTime::now() - Duration::from_secs(1);
    assert!(auth
        .store
        .replace_subject(&incarnation, revision, used_up)
        .await
        .unwrap());
    assert_eq!(
        ask("fixture-owner", USE, None).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );

    // The statement must still hold when the answer is released.
    let mut authority = Authority {
        subject: SubjectId::new("fixture-visitor"),
        owner: None,
        ceiling: Some(Authorization::new([Capability::UseOwnSandboxes])),
        expires_at: Some(SystemTime::now() + Duration::from_secs(60)),
        key_id: None,
        session: None,
    };
    assert_eq!(auth.check_creation_standing(&authority).await, Ok(()));
    authority.expires_at = Some(SystemTime::now() - Duration::from_secs(1));
    assert_eq!(
        auth.check_creation_standing(&authority).await,
        Err(StatusCode::FORBIDDEN)
    );
    let (status, body) = ask("fixture-visitor", USE, Some("x-fixture-erase")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!body.contains("fixture-proof"));
    assert_eq!(
        ask("fixture-visitor", USE, None).await.0,
        StatusCode::FORBIDDEN
    );
    server.abort();
}

/// What happens to the store of a person without a stored sign-in while the last check runs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Meanwhile {
    Nothing,
    SignInUsedUp,
    SignInReduced,
    StoreFails,
}

#[tokio::test]
async fn a_sign_in_that_appears_during_the_lookup_withholds_the_answer() {
    use Meanwhile::{Nothing, SignInReduced, SignInUsedUp, StoreFails};
    let visitor = SubjectId::new("fixture-visitor");
    for meanwhile in [Nothing, SignInUsedUp, SignInReduced, StoreFails] {
        for answer in [StatusCode::OK, StatusCode::CONFLICT] {
            let standing = Arc::new(Standing {
                final_read: Some(StandingGate::default()),
                ..Standing::default()
            });
            let (mut auth, _, _provider) = owner_auth(standing.clone()).await;
            let store = persistence::MemoryAuthStore::default();
            Arc::get_mut(&mut auth).unwrap().store = Arc::new(store.clone());
            let (signer, server) = trust_statements(&mut auth).await;
            let app = router(auth, standing.clone());
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let claims = json!({"sub":"fixture-visitor","principal_kind":"person","iss":ISSUER,"aud":AUDIENCE,
                "jti":uuid::Uuid::new_v4().to_string(),"iat":now,"exp":now+60,"nyx_service_id":SERVICE,
                "permissions":["cma:sandbox:use"]});
            let mut request = Request::post(LOOKUP_PATH)
                .header(jwt::HEADER, signer.token(&claims, "fixture-key"));
            if answer == StatusCode::CONFLICT {
                request = request.header("x-fixture-conflict", "true");
            }
            let lookup = tokio::spawn(app.oneshot(request.body(Body::empty()).unwrap()));
            let gate = standing.final_read.as_ref().unwrap();
            tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
                .await
                .expect("the final verification reached the standing read");
            let signed_in = |capabilities: Vec<Capability>, expires_at| {
                persistence::SubjectAuthState::new(
                    visitor.clone(),
                    Authorization::new(capabilities),
                    Profile::default(),
                    Some(persistence::DurableSubjectTokens {
                        access_token: persistence::SecretValue::new(
                            uuid::Uuid::new_v4().to_string(),
                        ),
                        refresh_token: None,
                        expires_at,
                    }),
                )
            };
            let (past, later) = (
                SystemTime::now() - Duration::from_secs(1),
                SystemTime::now() + Duration::from_secs(600),
            );
            match meanwhile {
                Nothing => {}
                SignInUsedUp => store
                    .put_subject(signed_in(vec![Capability::UseOwnSandboxes], past))
                    .await
                    .unwrap(),
                SignInReduced => store.put_subject(signed_in(vec![], later)).await.unwrap(),
                StoreFails => store.set_unavailable(true),
            }
            gate.release.notify_one();

            let response = lookup.await.unwrap().unwrap();
            let expected = if meanwhile == Nothing {
                answer
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            assert_eq!(response.status(), expected, "{meanwhile:?} {answer}");
            let body = axum::body::to_bytes(response.into_body(), 2048)
                .await
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&body).contains("fixture-proof"),
                meanwhile == Nothing,
                "{meanwhile:?} {answer}"
            );
            server.abort();
        }
    }
}

#[tokio::test]
async fn signed_proxy_receipt_respects_the_ceiling_and_request_proof_policy() {
    let (issuer, audience, service) = (ISSUER, AUDIENCE, SERVICE);
    let standing = Arc::new(Standing::default());
    let (mut auth, owner, provider) = owner_auth(standing.clone()).await;
    let (signer, server) = trust_statements(&mut auth).await;
    let app = router(auth.clone(), standing.clone());
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for (jti, aud, service_id, permissions, expected) in [
        (
            "first",
            audience,
            service,
            vec!["cma:sandbox:use"],
            StatusCode::OK,
        ),
        (
            "second",
            audience,
            service,
            vec!["cma:sandbox:use"],
            StatusCode::OK,
        ),
        ("narrow", audience, service, vec![], StatusCode::FORBIDDEN),
        (
            "audience",
            issuer,
            service,
            vec!["cma:sandbox:use"],
            StatusCode::UNAUTHORIZED,
        ),
        (
            "service",
            audience,
            "other",
            vec!["cma:sandbox:use"],
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let claims = json!({"sub":"fixture-owner","iss":issuer,"aud":aud,"jti":jti,
            "iat":now,"exp":now+60,"nyx_service_id":service_id,"permissions":permissions});
        let request = Request::post(LOOKUP_PATH)
            .header(jwt::HEADER, signer.token(&claims, "fixture-key"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected, "{jti}");
    }
    provider.reduced.store(true, Ordering::SeqCst);
    let claims = json!({"sub":"fixture-owner","iss":issuer,"aud":audience,"jti":"reduced-owner",
        "iat":now,"exp":now+60,"nyx_service_id":service,"permissions":["cma:sandbox:use"]});
    let request = Request::post(LOOKUP_PATH)
        .header(jwt::HEADER, signer.token(&claims, "fixture-key"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    provider.reduced.store(false, Ordering::SeqCst);
    let auth = auth.with_proxy_require_request_proof(true);
    let session = auth.issue_browser_login(owner).await.unwrap();
    let app = router(auth, standing);
    let claims = json!({"sub":"fixture-owner","iss":issuer,"aud":audience,"jti":"strict",
        "iat":now,"exp":now+60,"nyx_service_id":service,"permissions":["cma:sandbox:use"]});
    let cookie = format!("{AUTH_COOKIE}={session}");
    for cookie in [None, Some(cookie.as_str())] {
        let mut request =
            Request::post(LOOKUP_PATH).header(jwt::HEADER, signer.token(&claims, "fixture-key"));
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let browser_request = Request::post(LOOKUP_PATH)
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.oneshot(browser_request).await.unwrap().status(),
        StatusCode::OK
    );
    server.abort();
}

#[tokio::test]
async fn receipt_requires_live_provider_permissions_and_the_same_credential_at_release() {
    let standing = Arc::new(Standing::default());
    let (auth, owner, provider) = owner_auth(standing.clone()).await;
    let session = auth.issue_browser_login(owner).await.unwrap();
    let app = router(auth, standing);
    let request =
        || Request::post(LOOKUP_PATH).header("cookie", format!("{AUTH_COOKIE}={session}"));
    provider.revoked.store(true, Ordering::SeqCst);
    let response = app
        .clone()
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    provider.revoked.store(false, Ordering::SeqCst);
    provider.reduced.store(true, Ordering::SeqCst);
    let response = app
        .clone()
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    provider.reduced.store(false, Ordering::SeqCst);
    let response = app
        .clone()
        .oneshot(
            request()
                .header("x-fixture-rotate", "true")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = app
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn logout_during_final_standing_read_prevents_browser_receipt_release() {
    let standing = Arc::new(Standing {
        final_read: Some(StandingGate::default()),
        ..Standing::default()
    });
    let (auth, owner, _provider) = owner_auth(standing.clone()).await;
    let session = auth.issue_browser_login(owner).await.unwrap();
    let app = router(auth.clone(), standing.clone());
    let request = Request::post(LOOKUP_PATH)
        .header("cookie", format!("{AUTH_COOKIE}={session}"))
        .body(Body::empty())
        .unwrap();
    let lookup = tokio::spawn(app.oneshot(request));
    let gate = standing.final_read.as_ref().unwrap();
    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
        .await
        .expect("the final verification reached the standing read");
    auth.revoke_browser_login(&session).await.unwrap();
    gate.release.notify_one();

    let response = lookup.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(response.into_body(), 2048)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("fixture-proof"));
}

#[tokio::test]
async fn invalidated_provider_receipt_prevents_release_during_final_standing_read() {
    let standing = Arc::new(Standing {
        final_read: Some(StandingGate::default()),
        ..Standing::default()
    });
    let (auth, owner, _provider) = owner_auth(standing.clone()).await;
    let session = auth.issue_browser_login(owner.clone()).await.unwrap();
    let saved = auth.store.subject(&owner).await.unwrap().unwrap();
    let app = router(auth.clone(), standing.clone());
    let request = Request::post(LOOKUP_PATH)
        .header("cookie", format!("{AUTH_COOKIE}={session}"))
        .body(Body::empty())
        .unwrap();
    let lookup = tokio::spawn(app.oneshot(request));
    let gate = standing.final_read.as_ref().unwrap();
    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
        .await
        .expect("the final verification reached the standing read");

    auth.identity_store
        .invalidate_token(saved.tokens.as_ref().unwrap().access_token.expose());
    gate.release.notify_one();

    let response = lookup.await.unwrap().unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = axum::body::to_bytes(response.into_body(), 2048)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(body.get("proof_id").is_none());
    cookie_authorization::require_current_custody(&auth, &saved)
        .await
        .unwrap();
    assert!(auth
        .store
        .browser_login(&persistence::SecretDigest::identify(
            AUTH_COOKIE_DOMAIN,
            &session
        ))
        .await
        .unwrap()
        .is_some());
}
