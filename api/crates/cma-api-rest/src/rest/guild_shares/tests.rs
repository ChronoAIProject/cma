//! Guild share routes over the real Layer 2 service and in-memory records.
use super::*;
use crate::rest::public_contract_tests::Scenario;
use axum::{
    body::{to_bytes, Body},
    http::Request as HttpRequest,
    Extension,
};
use cma_trigger::guild_shares::{
    launch::{GuildLaunchGrantStore, GuildLaunchPolicy, GuildLaunchUseStore},
    AgentFacts, AgentPresence, GuildShare, GuildShareAgents, GuildShareId, GuildShareState,
    GuildShareStore, MAX_AGENT_LINEAGE,
};
use layer2_core::guild_shares::launch::InMemoryGuildLaunchGrantStore;
use layer2_core::guild_shares::launch::InMemoryGuildLaunchUseStore;
use layer2_core::guild_shares::InMemoryGuildShareStore;
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding},
    account_presence::KnownAccounts,
    AgentId, Authorization, Capability, SubjectId,
};
use serde_json::{json, Value};
use std::num::NonZeroU32;
use tower::ServiceExt as _;

mod launch;

const OWNER: &str = "guild-owner";
const STRANGER: &str = "guild-stranger";
const WORKSPACE: &str = "ws_alpha";
const SHARE: &str = "gsh_11111111111111111111111111111111";
const SECOND: &str = "gsh_22222222222222222222222222222222";
const SEEDED_AT: &str = "2026-12-01T00:00:00Z";

/// `agt_stranger*` belongs to another person, `agt_absent*` does not exist
/// and `agt_busy*` still has a turn open. Every other Agent is the owner's.
struct Agents;

#[async_trait::async_trait]
impl GuildShareAgents for Agents {
    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        let id = id.as_str();
        if id.starts_with("agt_absent") {
            return Ok(None);
        }
        let owner = if id.starts_with("agt_stranger") {
            STRANGER
        } else {
            OWNER
        };
        Ok(Some(AgentFacts {
            owner: SubjectId::new(owner),
            presence: AgentPresence::Present,
            turn_open: id.starts_with("agt_busy"),
            turn_running: id.starts_with("agt_busy"),
            awaiting_approval: None,
        }))
    }
}

struct Standing {
    erasing: bool,
}

#[async_trait::async_trait]
impl AccountStanding for Standing {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(self.erasing && subject.as_str() == OWNER)
    }
}

/// Storage that cannot be read. `panics` proves a refusal came before any read.
struct Unreadable {
    panics: bool,
}

impl Unreadable {
    fn fail<T>(&self) -> Result<T, GuildShareError> {
        assert!(!self.panics, "the request reached Guild share storage");
        Err(GuildShareError::Unavailable)
    }
}

#[async_trait::async_trait]
impl GuildShareStore for Unreadable {
    async fn insert(&self, _: &GuildShare) -> Result<(), GuildShareError> {
        self.fail()
    }
    async fn get(&self, _: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError> {
        self.fail()
    }
    async fn for_agent(
        &self,
        _: &SubjectId,
        _: &str,
        _: &AgentId,
    ) -> Result<Option<GuildShare>, GuildShareError> {
        self.fail()
    }
    async fn list(
        &self,
        _: &SubjectId,
        _: Option<&GuildShareId>,
        _: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError> {
        self.fail()
    }
    async fn replace(&self, _: u64, _: &GuildShare) -> Result<(), GuildShareError> {
        self.fail()
    }
}

fn share(id: &str, lineage: &[&str], state: GuildShareState, version: u64) -> GuildShare {
    let lineage: Vec<_> = lineage
        .iter()
        .map(|agent| AgentId((*agent).into()))
        .collect();
    GuildShare {
        share_id: GuildShareId(id.into()),
        owner: SubjectId::new(OWNER),
        guild_workspace_id: WORKSPACE.into(),
        current_agent_id: lineage.last().unwrap().clone(),
        agent_lineage: lineage,
        state,
        mapping_version: version,
        created_at: SEEDED_AT.into(),
        updated_at: SEEDED_AT.into(),
    }
}

async fn seeded(shares: Vec<GuildShare>) -> Arc<dyn GuildShareStore> {
    let store = InMemoryGuildShareStore::default();
    for share in shares {
        store.insert(&share).await.unwrap();
    }
    Arc::new(store)
}

fn router(store: Arc<dyn GuildShareStore>, admission: bool, erasing: bool) -> Router {
    let grants = Arc::new(InMemoryGuildLaunchGrantStore::default());
    let uses = Arc::new(InMemoryGuildLaunchUseStore::default());
    launch_router(store, grants, uses, launch_policy(), admission, erasing)
}

/// Launches on, with both limits configured.
fn launch_policy() -> GuildLaunchPolicy {
    GuildLaunchPolicy {
        enabled: true,
        daily_limit: NonZeroU32::new(5),
        total_limit: NonZeroU32::new(20),
    }
}

fn launch_router(
    store: Arc<dyn GuildShareStore>,
    grants: Arc<dyn GuildLaunchGrantStore>,
    uses: Arc<dyn GuildLaunchUseStore>,
    policy: GuildLaunchPolicy,
    admission: bool,
    erasing: bool,
) -> Router {
    let shares = Arc::new(GuildShareService::new(
        store,
        Arc::new(Agents),
        Arc::new(Standing { erasing }),
        admission,
    ));
    let grants = Arc::new(GuildLaunchGrantService::new(
        shares.clone(),
        grants,
        uses,
        Arc::new(Standing { erasing }),
        Arc::new(KnownAccounts::default()),
        policy,
    ));
    guild_shares_router(shares, grants)
}

/// Gives whoever is authenticated a verified personal sign-in of their own.
async fn personal_session(mut request: Request, next: Next) -> Response {
    if let Some(caller) = request.extensions().get::<AuthenticatedSubject>().cloned() {
        request
            .extensions_mut()
            .insert(OwnerSessionAuthority::verified_personal(caller.0));
    }
    next.run(request).await
}

fn signed_in(router: Router) -> Router {
    router.layer(axum::middleware::from_fn(personal_session))
}

/// Gives whoever is authenticated the identity provider's word that the
/// person themselves is calling, and no owner session.
async fn person_assertion(mut request: Request, next: Next) -> Response {
    if let Some(caller) = request.extensions().get::<AuthenticatedSubject>().cloned() {
        request
            .extensions_mut()
            .insert(GuildSharePerson::asserted(caller.0));
    }
    next.run(request).await
}

fn vouched_for(router: Router) -> Router {
    router.layer(axum::middleware::from_fn(person_assertion))
}

async fn call(
    router: &Router,
    subject: Option<&str>,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value, Option<String>) {
    // Giving a launch grant needs a request key; the rest take none.
    let key = (method == "POST" && path.ends_with("/launch-grants")).then_some("key-default");
    send(router, subject, method, path, key, body).await
}

async fn send(
    router: &Router,
    subject: Option<&str>,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value, Option<String>) {
    let mut request = HttpRequest::builder().method(method).uri(path);
    if let Some(key) = key {
        request = request.header("idempotency-key", key);
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let mut request = request
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    if let Some(subject) = subject {
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new(subject)));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
    }
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        cache,
    )
}

/// Every operation, each with a request that is valid for the seeded share.
fn operations() -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        ("GET", "/api/v1/guild-shares".into(), None),
        (
            "POST",
            "/api/v1/guild-shares".into(),
            Some(json!({"guild_workspace_id": WORKSPACE, "agent_id": "agt_two"})),
        ),
        ("GET", format!("/api/v1/guild-shares/{SHARE}"), None),
        (
            "POST",
            format!("/api/v1/guild-shares/{SHARE}/cancel"),
            Some(json!({"expected_version": 1})),
        ),
        (
            "POST",
            format!("/api/v1/guild-shares/{SHARE}/restore"),
            Some(json!({"expected_version": 1})),
        ),
        (
            "POST",
            format!("/api/v1/guild-shares/{SHARE}/replace-agent"),
            Some(json!({"expected_version": 1, "agent_id": "agt_two"})),
        ),
        (
            "GET",
            format!("/api/v1/guild-shares/{SHARE}/launch-grants"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/guild-shares/{SHARE}/launch-grants"),
            Some(launch::request(1, launch::EXPIRES)),
        ),
        (
            "POST",
            format!(
                "/api/v1/guild-shares/{SHARE}/launch-grants/{}/revoke",
                launch::GRANT
            ),
            None,
        ),
        (
            "GET",
            format!(
                "/api/v1/guild-shares/{SHARE}/launch-grants/{}/uses",
                launch::GRANT
            ),
            None,
        ),
    ]
}

#[tokio::test]
async fn missing_mismatched_and_binding_authority_cannot_manage_guild_shares() {
    let unreadable = || router(Arc::new(Unreadable { panics: true }), true, false);
    // A signed proxy key supplies only an ID. A contradictory direct
    // introspection supplies only a material digest. Neither proves both.
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    for (id, sha256) in [(Some("proxy".into()), None), (None, Some("a".repeat(64)))] {
        let app = unreadable();
        let (status, _, _) = ApprovalOrigin::AgentKey { id, sha256 }
            .scope(call(&app, Some(OWNER), "GET", PATH, None))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let no_session = unreadable();
    let another_persons_session = unreadable().layer(Extension(
        OwnerSessionAuthority::verified_personal(SubjectId::new(STRANGER)),
    ));
    let binding_key = signed_in(unreadable().layer(Extension(AuthMethod::BindingKey {
        binding_id: "binding-fixture".into(),
    })));
    let another_persons_assertion = unreadable().layer(Extension(GuildSharePerson::asserted(
        SubjectId::new(STRANGER),
    )));
    let binding_key_with_an_assertion =
        vouched_for(unreadable().layer(Extension(AuthMethod::BindingKey {
            binding_id: "binding-fixture".into(),
        })));
    for router in [
        no_session,
        another_persons_session,
        binding_key,
        another_persons_assertion,
        binding_key_with_an_assertion,
    ] {
        for (method, path, body) in operations() {
            let (status, problem, cache) = call(&router, Some(OWNER), method, &path, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
            assert_eq!(problem["code"], OWNER_SESSION_REQUIRED, "{method} {path}");
            assert_eq!(cache.as_deref(), Some("private, no-store"));
        }
    }
}

#[tokio::test]
async fn the_identity_providers_word_for_the_person_reaches_guild_shares() {
    let store = seeded(vec![share(SHARE, &["agt_one"], GuildShareState::Active, 1)]).await;
    let router = vouched_for(router(store, true, false));
    for (method, path, body) in operations() {
        let (_, problem, _) = call(&router, Some(OWNER), method, &path, body).await;
        assert_ne!(problem["code"], OWNER_SESSION_REQUIRED, "{method} {path}");
    }
    let (status, page, _) = call(&router, Some(OWNER), "GET", "/api/v1/guild-shares", None).await;
    assert_eq!(status, StatusCode::OK);
    // The share made by the operations above has an id of its own, which
    // sorts before or after the seeded one.
    let listed = page["items"].as_array().unwrap();
    assert!(listed.iter().any(|share| share["share_id"] == SHARE));
    // It speaks for that person alone: nobody else's share becomes visible.
    let path = format!("/api/v1/guild-shares/{SHARE}");
    let (status, _, _) = call(&router, Some(STRANGER), "GET", &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[test]
fn only_guild_share_paths_match() {
    for path in [
        "/api/v1/guild-shares",
        "/api/v1/guild-shares/",
        "/api/v1/guild-shares/gsh_1/launch-grants",
    ] {
        assert!(matches_path(path), "{path}");
    }
    for path in [
        "/api/v1/guild-shares-elsewhere",
        "/api/v1/guild-share",
        "/api/v1/guild",
        "/api/v1/account/deletion",
        "/v1/guild-shares",
        "api/v1/guild-shares",
    ] {
        assert!(!matches_path(path), "{path}");
    }
}

#[tokio::test]
async fn an_unauthenticated_request_is_refused_before_storage() {
    let router = signed_in(router(Arc::new(Unreadable { panics: true }), true, false));
    for (method, path, body) in operations() {
        let (status, problem, _) = call(&router, None, method, &path, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(problem["code"], "not_authenticated", "{method} {path}");
    }
}

#[tokio::test]
async fn another_persons_share_looks_exactly_like_a_missing_one() {
    let store = seeded(vec![share(SHARE, &["agt_one"], GuildShareState::Active, 1)]).await;
    let router = signed_in(router(store, true, false));
    let absent = "gsh_00000000000000000000000000000000";
    for (method, path, body) in operations() {
        if !path.contains(SHARE) {
            continue;
        }
        let foreign = call(&router, Some(STRANGER), method, &path, body.clone()).await;
        let missing = call(
            &router,
            Some(STRANGER),
            method,
            &path.replace(SHARE, absent),
            body,
        )
        .await;
        assert_eq!(foreign.0, StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(foreign.1["code"], "guild_share_not_found");
        assert_eq!(foreign, missing, "{method} {path}");
    }
    let (_, page, _) = call(&router, Some(STRANGER), "GET", "/api/v1/guild-shares", None).await;
    assert_eq!(page, json!({"items": [], "next": null}));
}

#[tokio::test]
async fn creating_reports_whether_a_share_was_made() {
    let router = signed_in(router(seeded(Vec::new()).await, true, false));
    let body = json!({"guild_workspace_id": WORKSPACE, "agent_id": "agt_one"});
    let path = "/api/v1/guild-shares";
    let (status, created, _) = call(&router, Some(OWNER), "POST", path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["state"], "active");
    assert_eq!(created["mapping_version"], 1);
    assert_eq!(created["agent_lineage"], json!(["agt_one"]));
    assert!(created.get("owner").is_none());
    let (status, repeated, _) = call(&router, Some(OWNER), "POST", path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(repeated, created);
    for agent in ["agt_stranger", "agt_absent"] {
        let body = json!({"guild_workspace_id": WORKSPACE, "agent_id": agent});
        let (status, problem, _) = call(&router, Some(OWNER), "POST", path, Some(body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{agent}");
        assert_eq!(problem["code"], "guild_share_not_found", "{agent}");
    }
}

#[tokio::test]
async fn pages_follow_the_cursor() {
    let third = "gsh_33333333333333333333333333333333";
    let store = seeded(vec![
        share(SHARE, &["agt_one"], GuildShareState::Active, 1),
        share(SECOND, &["agt_two"], GuildShareState::Cancelled, 2),
        share(third, &["agt_three"], GuildShareState::Active, 1),
    ])
    .await;
    let router = signed_in(router(store, true, false));
    let read = |query: String| {
        let router = router.clone();
        async move {
            let path = format!("/api/v1/guild-shares{query}");
            call(&router, Some(OWNER), "GET", &path, None).await
        }
    };
    let (_, first, cache) = read("?limit=2".into()).await;
    assert_eq!(cache.as_deref(), Some("private, no-store"));
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert_eq!(first["next"], SECOND);
    let (_, last, _) = read(format!("?limit=2&cursor={SECOND}")).await;
    assert_eq!(last["items"][0]["share_id"], third);
    assert_eq!(last["next"], Value::Null);
    let (_, all, _) = read(String::new()).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 3);
    assert_eq!(all["next"], Value::Null);
    for query in ["?limit=0", "?limit=101", "?limit=two", "?unknown=1"] {
        let (status, problem, _) = read(query.into()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(problem["code"], "guild_share_invalid", "{query}");
    }
}

#[tokio::test]
async fn with_the_switch_off_shares_can_be_read_and_cancelled_but_not_made() {
    let store = seeded(vec![
        share(SHARE, &["agt_one"], GuildShareState::Active, 1),
        share(SECOND, &["agt_two"], GuildShareState::Cancelled, 2),
    ])
    .await;
    let router = signed_in(router(store, false, false));
    let refused = [
        (
            "/api/v1/guild-shares".to_owned(),
            json!({"guild_workspace_id": WORKSPACE, "agent_id": "agt_three"}),
        ),
        (
            format!("/api/v1/guild-shares/{SECOND}/restore"),
            json!({"expected_version": 2}),
        ),
        (
            format!("/api/v1/guild-shares/{SHARE}/replace-agent"),
            json!({"expected_version": 1, "agent_id": "agt_three"}),
        ),
    ];
    for (path, body) in refused {
        let (status, problem, _) = call(&router, Some(OWNER), "POST", &path, Some(body)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(problem["code"], "guild_shares_disabled", "{path}");
    }
    let (status, page, _) = call(&router, Some(OWNER), "GET", "/api/v1/guild-shares", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let path = format!("/api/v1/guild-shares/{SHARE}/cancel");
    let body = json!({"expected_version": 1});
    let (status, cancelled, _) = call(&router, Some(OWNER), "POST", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["mapping_version"], 2);
}

#[tokio::test]
async fn a_change_names_the_version_it_was_based_on() {
    let store = seeded(vec![share(SHARE, &["agt_one"], GuildShareState::Active, 1)]).await;
    let router = signed_in(router(store, true, false));
    let post = |action: &'static str, body: Value| {
        let router = router.clone();
        async move {
            let path = format!("/api/v1/guild-shares/{SHARE}/{action}");
            let (status, body, _) = call(&router, Some(OWNER), "POST", &path, Some(body)).await;
            (status, body)
        }
    };
    let (status, problem) = post("cancel", json!({"expected_version": 7})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "guild_share_version_conflict");
    let replacement = json!({"expected_version": 1, "agent_id": "agt_two"});
    let (status, replaced) = post("replace-agent", replacement).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replaced["current_agent_id"], "agt_two");
    assert_eq!(replaced["agent_lineage"], json!(["agt_one", "agt_two"]));
    assert_eq!(replaced["mapping_version"], 2);
    let (status, cancelled) = post("cancel", json!({"expected_version": 2})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["mapping_version"], 3);
    let (status, restored) = post("restore", json!({"expected_version": 3})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restored["state"], "active");
    assert_eq!(restored["share_id"], SHARE);
    for body in [json!({}), json!({"expected_version": 4, "extra": true})] {
        let (status, problem) = post("cancel", body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(problem["code"], "invalid_json");
    }
}

#[tokio::test]
async fn an_oversized_body_is_refused() {
    let router = signed_in(router(Arc::new(Unreadable { panics: true }), true, false));
    let body = json!({"guild_workspace_id": "w".repeat(MAX_BODY_BYTES), "agent_id": "agt_one"});
    let path = "/api/v1/guild-shares";
    let (status, problem, _) = call(&router, Some(OWNER), "POST", path, Some(body)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(problem["code"], "invalid_json");
}

#[test]
fn every_refusal_has_one_public_status() {
    let expected = [
        (GuildShareError::Forbidden, 403),
        (GuildShareError::AccountDeletionInProgress, 403),
        (GuildShareError::NotFound, 404),
        (GuildShareError::Invalid("fixture"), 400),
        (GuildShareError::VersionConflict, 409),
        (GuildShareError::StateConflict, 409),
        (GuildShareError::Closed, 409),
        (GuildShareError::AgentSuperseded, 409),
        (GuildShareError::AgentAlreadyShared, 409),
        (GuildShareError::SuccessorInLineage, 409),
        (GuildShareError::LineageFull, 409),
        (GuildShareError::HandoverPending, 409),
        (GuildShareError::Disabled, 503),
        (GuildShareError::Unavailable, 503),
    ];
    for (error, status) in expected {
        let code = error.code();
        let response = GuildShareProblem(error).into_response();
        assert_eq!(response.status().as_u16(), status, "{code}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
    }
}

/// Contract scenarios are named `guild_share_<mode>__<case>`. The mode picks
/// the caller, the service and the seeded records. Modes that start with
/// `owner` are also replayed by another tenant in the isolation proof.
pub(crate) async fn contract_scenario(name: &str) -> Option<Scenario> {
    let mode = name.strip_prefix("guild_share_")?.split("__").next()?;
    let active = GuildShareState::Active;
    let seeds = match mode {
        "empty" => Vec::new(),
        "owner_cancelled" => vec![share(SHARE, &["agt_one"], GuildShareState::Cancelled, 2)],
        "closed" => vec![share(SHARE, &["agt_one"], GuildShareState::Closed, 2)],
        "replaced" => vec![share(SHARE, &["agt_one", "agt_two"], active, 2)],
        "handover" => vec![share(SHARE, &["agt_busy", "agt_two"], active, 2)],
        "full" => {
            let agents: Vec<_> = (0..MAX_AGENT_LINEAGE)
                .map(|index| format!("agt_l{index:03}"))
                .collect();
            let lineage: Vec<_> = agents.iter().map(String::as_str).collect();
            vec![share(SHARE, &lineage, active, 256)]
        }
        "paired" => vec![
            share(SHARE, &["agt_one"], active, 1),
            share(SECOND, &["agt_two"], active, 1),
        ],
        _ => vec![share(SHARE, &["agt_one"], active, 1)],
    };
    let store = if mode == "unavailable" {
        Arc::new(Unreadable { panics: false })
    } else {
        seeded(seeds).await
    };
    let (grants, uses, policy) = launch::contract_records(mode).await;
    let (admission, erasing) = (mode != "disabled", mode == "erasing");
    let mut router = launch_router(store, grants, uses, policy, admission, erasing);
    if mode == "binding" {
        router = router.layer(Extension(AuthMethod::BindingKey {
            binding_id: "binding-fixture".into(),
        }));
    }
    if mode != "nonpersonal" {
        router = signed_in(router);
    }
    Some(Scenario {
        router,
        subject: match mode {
            "anonymous" => None,
            "foreign" => Some(STRANGER),
            _ => Some(OWNER),
        },
        authorization: if mode == "forbidden" {
            Authorization::none()
        } else {
            Authorization::new([Capability::UseOwnSandboxes])
        },
        symbols: Default::default(),
    })
}

#[tokio::test]
async fn management_logs_one_decision_and_only_the_digest_of_the_verified_id() {
    use layer2_core::sandbox::agent_io::ApprovalOrigin;
    use sha2::{Digest, Sha256};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Output(Mutex<Vec<u8>>);
    impl std::io::Write for &Output {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let output = Arc::new(Output::default());
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_writer(output.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let key_id = "synthetic-parent-id";
    let hash = "a".repeat(64);
    for (kind, origin) in [
        ("owner", ApprovalOrigin::Person),
        ("signed_person", ApprovalOrigin::Person),
        (
            "agent_key",
            ApprovalOrigin::AgentKey {
                id: Some(key_id.into()),
                sha256: Some(hash.clone()),
            },
        ),
    ] {
        let store = seeded(vec![share(SHARE, &["agt_a"], GuildShareState::Active, 1)]).await;
        let app = router(store, true, false);
        let app = match kind {
            "owner" => signed_in(app),
            "signed_person" => vouched_for(app),
            _ => app,
        };
        origin
            .scope(async {
                let path = format!("{PATH}/{SHARE}");
                assert_eq!(
                    call(&app, Some(OWNER), "GET", &path, None).await.0,
                    StatusCode::OK
                );
                for status in [StatusCode::OK, StatusCode::CONFLICT] {
                    assert_eq!(
                        call(
                            &app,
                            Some(OWNER),
                            "POST",
                            &format!("{path}/cancel"),
                            Some(json!({"expected_version":1}))
                        )
                        .await
                        .0,
                        status
                    );
                }
            })
            .await;
        let bytes = std::mem::take(&mut *output.0.lock().unwrap());
        let log = String::from_utf8(bytes).unwrap();
        assert!(!log.contains(key_id) && !log.contains(&hash) && !log.contains(SHARE));
        let events: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|event| event["fields"]["event"] == "owner_management_decision")
            .collect();
        assert_eq!(events.len(), 1);
        let fields = &events[0]["fields"];
        assert_eq!(fields["approver"], kind);
        if kind == "agent_key" {
            assert_eq!(
                fields["key_id_sha256"],
                format!("{:x}", Sha256::digest(key_id.as_bytes()))
            );
        } else {
            assert!(fields.get("key_id_sha256").is_none());
        }
    }
}
