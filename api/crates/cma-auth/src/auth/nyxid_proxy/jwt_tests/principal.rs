//! The caller kind an assertion may carry: what it takes to name a person,
//! and what that opens once the request has passed through authentication.
use super::*;
use crate::auth::{attach_subject, AuthMode, AuthState};
use axum::{
    body::{to_bytes, Body},
    http::Request,
    routing::get,
    Extension,
};
use layer1_public::{
    rest::{GuildLaunchGrantService, GuildLaunchPolicy, GuildSharePerson, GuildShareService},
    AuthenticatedSubject,
};
use layer2_core::{
    account_deletion::{
        AccountDeletionService, AvailableAccounts, MemoryAccountDeletionStore,
        OwnerSessionAuthority,
    },
    guild_shares::{
        launch::{InMemoryGuildLaunchGrantStore, InMemoryGuildLaunchUseStore},
        AgentFacts, GuildShareAgents, GuildShareError, InMemoryGuildShareStore,
    },
    legal_consent::{LegalConsentService, LegalTerms, MemoryLegalConsentStore},
    AgentId, Caller,
};
use tower::ServiceExt as _;

const OWNER: &str = "owner";
const GUILD_SHARES: &str = "/api/v1/guild-shares";
const MISSING_SHARE_GRANTS: &str =
    "/api/v1/guild-shares/gsh_00000000000000000000000000000000/launch-grants";
const OWNER_SESSION_REQUIRED: &str = "guild_share_owner_session_required";
/// The version of the terms the test deployment publishes.
const TERMS: &str = "2026-01";

/// An assertion as an issuer without caller claims writes it.
fn legacy(at: i64) -> Value {
    claims(at)
}

fn with(at: i64, fields: Value) -> Value {
    let mut value = claims(at);
    for (name, field) in fields.as_object().unwrap() {
        value[name] = field.clone();
    }
    value
}

fn person(at: i64) -> Value {
    with(at, json!({"principal_kind": "person"}))
}

/// Every assertion that verifies and still names no person.
fn not_a_person(at: i64) -> Vec<(&'static str, Value)> {
    vec![
        ("no caller claims", legacy(at)),
        ("null kind", with(at, json!({"principal_kind": null}))),
        (
            "agent key",
            with(
                at,
                json!({"principal_kind": "agent", "api_key_id": "key-1", "owner_sub": OWNER}),
            ),
        ),
        (
            "agent acting for another owner",
            with(
                at,
                json!({"principal_kind": "agent", "api_key_id": "key-1",
                    "agent_id": "agent-1", "owner_sub": "someone-else"}),
            ),
        ),
        (
            "organization agent",
            with(
                at,
                json!({"principal_kind": "agent", "org_id": "org-1", "agent_id": "agent-1"}),
            ),
        ),
        (
            "service account",
            with(at, json!({"principal_kind": "service_account"})),
        ),
        ("unknown kind", with(at, json!({"principal_kind": "robot"}))),
        ("empty kind", with(at, json!({"principal_kind": ""}))),
        (
            "other spelling",
            with(at, json!({"principal_kind": "Person"})),
        ),
        (
            "person with a key",
            with(
                at,
                json!({"principal_kind": "person", "api_key_id": "key-1"}),
            ),
        ),
        (
            "person with an agent",
            with(
                at,
                json!({"principal_kind": "person", "agent_id": "agent-1"}),
            ),
        ),
        (
            "person with an organization",
            with(at, json!({"principal_kind": "person", "org_id": "org-1"})),
        ),
        (
            "person for another owner",
            with(
                at,
                json!({"principal_kind": "person", "owner_sub": "someone-else"}),
            ),
        ),
    ]
}

fn verified(value: &Value, at: i64) -> VerifiedIdentity {
    verify_locally(&Signer::primary().token(value, "key-1"), at).unwrap()
}

#[test]
fn an_assertion_without_caller_claims_still_verifies_and_names_no_person() {
    let at = now();
    let identity = verified(&legacy(at), at);
    assert_eq!(identity.subject, OWNER);
    assert_eq!(identity.permissions, ["cma:sandbox:use", "cma:agent:write"]);
    assert!(!identity.person);
}

#[test]
fn only_a_person_kind_that_nothing_contradicts_names_a_person() {
    let at = now();
    assert!(verified(&person(at), at).person);
    // An issuer may repeat the subject as the responsible owner.
    assert!(
        verified(
            &with(at, json!({"principal_kind": "person", "owner_sub": OWNER})),
            at
        )
        .person
    );
    for (case, value) in not_a_person(at) {
        let identity = verified(&value, at);
        assert_eq!(identity.subject, OWNER, "{case}");
        assert!(!identity.person, "{case}");
    }
}

#[test]
fn the_application_a_person_came_through_changes_nothing() {
    let at = now();
    let facts = |identity: VerifiedIdentity| {
        (
            identity.subject,
            identity.permissions,
            identity.service_id,
            identity.expires_at,
            identity.person,
            identity.agent_key,
        )
    };
    let agent = with(
        at,
        json!({"principal_kind": "agent", "api_key_id": "key-1", "owner_sub": OWNER}),
    );
    for (case, value) in [
        ("person", person(at)),
        ("no caller claims", legacy(at)),
        ("agent key", agent),
    ] {
        let without = facts(verified(&value, at));
        for client in [json!("app-1"), json!(""), json!(null)] {
            let mut named = value.clone();
            named["client_id"] = client.clone();
            assert_eq!(facts(verified(&named, at)), without, "{case}: {client}");
        }
    }
}

#[test]
fn caller_claims_are_strings_and_any_other_unknown_claim_is_still_refused() {
    let at = now();
    for field in [
        "principal_kind",
        "api_key_id",
        "owner_sub",
        "org_id",
        "agent_id",
        "client_id",
    ] {
        for wrong in [json!(1), json!(true), json!(["person"]), json!({})] {
            let mut value = claims(at);
            value[field] = wrong.clone();
            assert_eq!(
                verify_locally(&Signer::primary().token(&value, "key-1"), at).unwrap_err(),
                VerifyError::Rejected("token_claims"),
                "{field} = {wrong}"
            );
        }
    }
    let unknown = with(at, json!({"principal": "person"}));
    assert_eq!(
        verify_locally(&Signer::primary().token(&unknown, "key-1"), at).unwrap_err(),
        VerifyError::Rejected("token_claims")
    );
}

/// No Agent exists: these tests share none.
struct NoAgents;

#[async_trait::async_trait]
impl GuildShareAgents for NoAgents {
    async fn facts(&self, _: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        Ok(None)
    }
}

/// Reports which personal evidence authentication attached to the request.
async fn evidence(
    Extension(caller): Extension<AuthenticatedSubject>,
    session: Option<Extension<OwnerSessionAuthority>>,
    person: Option<Extension<GuildSharePerson>>,
) -> String {
    format!(
        "{}:session={}:person={}",
        caller.subject(),
        session.is_some(),
        person.is_some()
    )
}

/// The real Guild share, account deletion, legal consent and account quota
/// routes behind the real authentication, which verifies assertions against
/// the test signer. Direct requests would be a trusted `direct` subject.
fn app(require_request_proof: bool) -> Router {
    let verifier = Verifier {
        config: config("https://nyx.example/jwks".into()),
        cache: Cache::with_fetcher(
            signing_keys::Config::new(CACHE_TTL, 1),
            KeySet::parse,
            transport_error,
            Arc::new(FakeFetcher {
                body: Arc::new(RwLock::new(key_set().to_string())),
                status: Arc::new(RwLock::new(StatusCode::OK)),
                calls: Arc::new(AtomicUsize::new(0)),
                gate: Arc::new(Gate::new()),
            }),
        ),
    };
    let mut auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Trusted {
            subject: "direct".into(),
        },
        None,
    )
    .with_proxy_require_request_proof(require_request_proof);
    Arc::get_mut(&mut auth).unwrap().identity_proxy = Some(verifier);

    let shares = Arc::new(GuildShareService::new(
        Arc::new(InMemoryGuildShareStore::default()),
        Arc::new(NoAgents),
        Arc::new(AvailableAccounts),
        true,
    ));
    let grants = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        Arc::new(InMemoryGuildLaunchGrantStore::default()),
        Arc::new(InMemoryGuildLaunchUseStore::default()),
        Arc::new(AvailableAccounts),
        Arc::new(layer2_core::account_presence::UnaskedAccounts),
        // Launches are off: reading a share's grants does not depend on it.
        GuildLaunchPolicy::default(),
    ));
    let deletion = Arc::new(AccountDeletionService::new(
        Arc::new(MemoryAccountDeletionStore::default()),
        Arc::new(AvailableAccounts),
        true,
    ));
    let consent = Arc::new(LegalConsentService::new(
        Some(
            LegalTerms::new(
                TERMS,
                "https://cma.example/terms",
                "https://cma.example/privacy",
            )
            .unwrap(),
        ),
        Arc::new(MemoryLegalConsentStore::default()),
    ));
    Router::new()
        .merge(layer1_public::rest::guild_shares_router(shares, grants))
        .merge(layer1_public::rest::account_deletion_router(deletion))
        .merge(layer1_public::rest::legal_consent::legal_consent_router(
            consent,
        ))
        .merge(layer1_public::rest::account_quota::router(Arc::new(
            quota::AccountLimits,
        )))
        .route("/api/v1/account/privacy-export", get(evidence))
        .route("/api/v1/agents", get(evidence))
        .route(
            "/api/v1/agents/a/approvals/r",
            axum::routing::post(approval_origin::question_origin),
        )
        .route(
            "/api/v1/agents/a/access-requests/r/approve",
            axum::routing::post(approver),
        )
        .route(
            "/api/v1/agents/a/service-access",
            axum::routing::put(approver),
        )
        .route("/api/v1/guild-shares-elsewhere", get(evidence))
        .layer(axum::middleware::from_fn_with_state(auth, attach_subject))
}

async fn send(
    app: &Router,
    method: &str,
    path: &str,
    assertion: Option<&Value>,
) -> (StatusCode, String) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(assertion) = assertion {
        request = request.header(HEADER, Signer::primary().token(assertion, "key-1"));
    }
    // A write carries what its route would accept from an owner session,
    // so a refusal is for the missing session and nothing else.
    let body = if method == "PUT" {
        request = request.header(axum::http::header::CONTENT_TYPE, "application/json");
        Body::from(json!({ "version": TERMS }).to_string())
    } else {
        Body::empty()
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

fn code(body: &str) -> Value {
    serde_json::from_str::<Value>(body).unwrap()["code"].clone()
}

#[tokio::test]
async fn a_person_assertion_reaches_the_persons_own_guild_shares() {
    let app = app(false);
    let at = now();
    let (status, body) = send(&app, "GET", GUILD_SHARES, Some(&person(at))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["items"],
        json!([])
    );
    // Launch grants sit behind the same gate: the request reaches the share
    // lookup, which finds nothing for this owner.
    let (status, body) = send(&app, "GET", MISSING_SHARE_GRANTS, Some(&person(at))).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn every_other_assertion_is_refused_at_guild_shares_as_before() {
    let app = app(false);
    let at = now();
    for (case, assertion) in not_a_person(at) {
        for path in [GUILD_SHARES, MISSING_SHARE_GRANTS] {
            let (status, body) = send(&app, "GET", path, Some(&assertion)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{case} {path}: {body}");
            assert_eq!(code(&body), OWNER_SESSION_REQUIRED, "{case} {path}");
        }
    }
    // An assertion that names an agent's actor as its subject stays that
    // actor: it is refused here and is never read as the responsible owner.
    let actor = with(
        at,
        json!({"sub": "actor", "principal_kind": "agent", "agent_id": "agent-1",
            "api_key_id": "key-1", "owner_sub": OWNER}),
    );
    let (status, body) = send(&app, "GET", GUILD_SHARES, Some(&actor)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), OWNER_SESSION_REQUIRED);
    let (_, seen) = send(&app, "GET", "/api/v1/agents", Some(&actor)).await;
    assert_eq!(seen, "actor:session=false:person=false");
}

#[tokio::test]
async fn a_person_assertion_is_no_owner_session_anywhere_else() {
    let app = app(false);
    let at = now();
    let person = person(at);
    for (method, path, refusal) in [
        (
            "GET",
            "/api/v1/account/deletion",
            "account_deletion_requires_owner_session",
        ),
        (
            "POST",
            "/api/v1/account/deletion",
            "account_deletion_requires_owner_session",
        ),
        (
            "GET",
            "/api/v1/account/legal-consent",
            "legal_consent_requires_owner_session",
        ),
        (
            "PUT",
            "/api/v1/account/legal-consent",
            "legal_consent_requires_owner_session",
        ),
    ] {
        let (status, body) = send(&app, method, path, Some(&person)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
        assert_eq!(code(&body), refusal, "{method} {path}");
    }
    // The limits are the one account route that the assertion may read.
    let (status, body) = send(&app, "GET", "/api/v1/account/quota", Some(&person)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Neither the owner session nor the Guild evidence is attached outside
    // the Guild share routes, a path that merely begins like them included.
    for path in [
        "/api/v1/account/privacy-export",
        "/api/v1/agents",
        "/api/v1/guild-shares-elsewhere",
    ] {
        let (status, seen) = send(&app, "GET", path, Some(&person)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(seen, "owner:session=false:person=false", "{path}");
    }
}

#[tokio::test]
async fn requiring_a_request_proof_refuses_every_assertion_before_it_is_read() {
    let app = app(true);
    let at = now();
    for assertion in [person(at), legacy(at)] {
        for path in [GUILD_SHARES, "/api/v1/agents"] {
            let (status, body) = send(&app, "GET", path, Some(&assertion)).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {body}");
            assert_eq!(code(&body), "nyxid_proxy_request_proof_required", "{path}");
        }
    }
}

#[test]
fn proxy_approval_requires_a_signed_personal_key_of_the_subject() {
    let at = now();
    let fields = json!({"principal_kind":"agent","api_key_id":"key-1","owner_sub":OWNER,"agent_id":"thread-agent"});
    let identity = verified(&with(at, fields.clone()), at);
    assert!(!identity.person);
    assert_eq!(identity.agent_key.as_deref(), Some("key-1"));
    assert!(verified(&legacy(at), at).agent_key.is_none());
    for (name, value) in [
        ("owner_sub", json!("other")),
        ("owner_sub", Value::Null),
        ("org_id", json!("org")),
        ("principal_kind", json!("service_account")),
        ("principal_kind", json!("person")),
        ("api_key_id", json!("..")),
        ("api_key_id", Value::Null),
        ("agent_id", json!(" ")),
    ] {
        let mut bad = fields.clone();
        bad[name] = value;
        assert!(verified(&with(at, bad), at).agent_key.is_none(), "{name}");
    }
}

async fn approver(
    person: Option<Extension<layer2_core::sandbox::agent_access::SignedApprover>>,
) -> StatusCode {
    if person.is_some_and(|Extension(proof)| proof.owner.as_str() == OWNER && proof.key.is_none()) {
        StatusCode::OK
    } else {
        StatusCode::FORBIDDEN
    }
}

#[tokio::test]
async fn proxy_approval_person_proof_is_explicit_and_limited_to_approval() {
    let app = app(false);
    let at = now();
    let path = "/api/v1/agents/a/access-requests/r/approve";
    let owner = person(at);
    assert_eq!(
        send(&app, "POST", path, Some(&owner)).await.0,
        StatusCode::OK
    );
    for assertion in [
        legacy(at),
        person(at - 61),
        with(at, json!({"principal_kind":"person","api_key_id":"key"})),
    ] {
        assert_eq!(
            send(&app, "POST", path, Some(&assertion)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        send(&app, "PUT", "/api/v1/agents/a/service-access", Some(&owner))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
}

#[path = "approval_origin_tests.rs"]
mod approval_origin;
#[path = "quota_tests.rs"]
mod quota;
