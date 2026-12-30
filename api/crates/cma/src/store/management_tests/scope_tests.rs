//! Check the exact provider grant before a new personal Bot is materialized.
use super::*;
use crate::auth::{keys::scope_plan_fixture, persistence::MemoryAuthStore};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json,
};
use layer2_core::profiles::{
    content_digest, private_agent_profile_id, private_sandbox_profile_id,
    private_workspace_profile_id,
    store::{AgentProfileStore, SandboxProfileStore, WorkspaceProfileStore},
    AgentProfileContent, PermissionLevel, ThinkingEffort,
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    Arc,
};

#[derive(Default)]
pub(super) struct Grants {
    calendar: AtomicBool,
    unavailable: AtomicBool,
    reads: AtomicUsize,
    writes: AtomicUsize,
}

impl Grants {
    pub(super) fn routes(self: &Arc<Self>) -> Router<Arc<MemoryAuthStore>> {
        let detail = self.clone();
        let effects = self.clone();
        Router::new()
            .route("/api/v1/user-services", get(services))
            .route(
                "/api/v1/api-keys/scope-plan",
                post(|Json(body): Json<Value>| async move {
                    Json(scope_plan_fixture("owner", &body, &["route-node"]))
                }),
            )
            .route(
                "/api/v1/api-keys/{id}",
                get(move |Path(id): Path<String>| async move {
                    detail.reads.fetch_add(1, SeqCst);
                    if detail.unavailable.load(SeqCst) {
                        return Err(StatusCode::SERVICE_UNAVAILABLE);
                    }
                    let mut allowed = vec!["cma-route"];
                    if detail.calendar.load(SeqCst) {
                        allowed.push("calendar-route");
                    }
                    if id == "missing-cma" {
                        allowed.retain(|s| *s != "cma-route");
                    }
                    Ok(Json(json!({
                        "id":id, "credential_source":{"type":"personal"}, "purpose":"general",
                        "scopes":"proxy read", "is_active":true, "state_version":1,
                        "allow_all_services":id=="all", "allow_all_nodes":false,
                        "allow_auto_connected_services":false, "allowed_service_ids":allowed,
                        "allowed_node_ids":["route-node"]
                    })))
                }),
            )
            .route(
                "/api/v1/api-keys",
                post(move || async move {
                    effects.writes.fetch_add(1, SeqCst);
                    StatusCode::INTERNAL_SERVER_ERROR
                }),
            )
    }
}

async fn services(headers: HeaderMap, State(store): State<Arc<MemoryAuthStore>>) -> Json<Value> {
    let login = store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap()
        .tokens
        .unwrap();
    assert!(headers["authorization"] == format!("Bearer {}", login.access_token.expose()));
    Json(json!([
        {"id":"cma-route","catalog_service_id":"management","is_active":true},
        {"id":"model-route","slug":"chrono-llm-public","is_active":true},
        {"id":"tools-route","slug":"ornn-api","is_active":true},
        {"id":"calendar-route","slug":"calendar","is_active":true},
        {"id":"files-route","slug":"files","is_active":true}
    ]))
}

// Private inline profiles are hidden from ordinary profile lists. Inspect
// their exact materialization IDs, including the first write in the resolver.
async fn check_inline_profiles(f: &Fixture, key: &str, present: bool) {
    let owner = SubjectId::new("owner");
    let agent = AgentProfileContent {
        isolated_agent: false,
        model: Some("test".into()),
        thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Autonomous,
        skills: vec![],
        system_prompt: String::new(),
    };
    let digest = content_digest(&(
        key,
        None::<String>,
        layer3_adapter::SandboxCapacity::default(),
        agent,
        crate::config::REQUIRED_BASELINE_SERVICES,
    ))
    .unwrap();
    let key = |kind: &str| format!("event-gateway:{digest}:{kind}");
    let agent = private_agent_profile_id(&owner, &key("agent")).unwrap();
    let workspace = private_workspace_profile_id(&owner, &key("workspace")).unwrap();
    let sandbox = private_sandbox_profile_id(&owner, &key("sandbox")).unwrap();
    assert_eq!(
        f.profiles.agent_profile(&agent).await.unwrap().is_some(),
        present
    );
    assert_eq!(
        f.profiles
            .workspace_profile(&workspace)
            .await
            .unwrap()
            .is_some(),
        present
    );
    assert_eq!(
        f.profiles
            .sandbox_profile(&sandbox)
            .await
            .unwrap()
            .is_some(),
        present
    );
}

async fn exercise_scope(named: bool) {
    // Named profile resolution is fixed by the fixture. The Mongo catalogue
    // transaction requires its own pin records, so use a memory Bot store here.
    let f = if named {
        Fixture::with_store(Some(Arc::new(InMemoryBotStore::default()))).await
    } else {
        Fixture::new().await
    };
    f.sign_in("owner", true, 3600).await;
    let mut body = create_bot();
    if named {
        body.as_object_mut().unwrap().remove("agent");
        body["profile"] = json!({"id":"agp_test","revision":1});
        body["sandbox_profile"] = json!({"id":"sbp_test","revision":1});
    } else {
        body["agent"]["permissions"] = json!({"services":["calendar"]});
    }
    let grants = &f.grants;
    let key = unique();
    for who in ["outside", "second"] {
        let denied = f.send(who, "POST", BOTS, &body, &key, 403).await;
        assert_eq!(denied["code"], "bot_forbidden");
    }
    grants.unavailable.store(true, SeqCst);
    let error = f.send("outside", "POST", BOTS, &body, &key, 503).await;
    assert_eq!(error["code"], "bot_unavailable");
    assert!(f.bots.pending(None, 20).await.unwrap().is_empty());
    assert!(f
        .bots
        .list(&SubjectId::new("owner"), None, 20)
        .await
        .unwrap()
        .is_empty());
    check_inline_profiles(&f, &key, false).await;
    assert_eq!(grants.reads.load(SeqCst), 3);

    grants.unavailable.store(false, SeqCst);
    grants.calendar.store(true, SeqCst);
    f.send("missing-cma", "POST", BOTS, &body, &key, 403).await;
    let result = f.send("outside", "POST", BOTS, &body, &key, 201).await;
    let row = f
        .bots
        .get(result["bot_id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(row
        .profiles
        .sandbox
        .content
        .service_scopes
        .iter()
        .any(|s| s.as_str() == "calendar"));
    assert!(row.ownership.is_none());
    check_inline_profiles(&f, &key, !named).await;
    let reads = grants.reads.load(SeqCst);
    grants.calendar.store(false, SeqCst);
    assert_eq!(
        result,
        f.send("outside", "POST", BOTS, &body, &key, 201).await
    );
    assert_eq!(reads, grants.reads.load(SeqCst));
    assert_eq!(f.bots.pending(None, 20).await.unwrap().len(), 1);
    f.send("outside", "POST", BOTS, &body, &unique(), 403).await;
    f.send("all", "POST", BOTS, &body, &unique(), 201).await;
    let mut baseline = create_bot();
    let mut two = create_bot();
    if named {
        baseline = body.clone();
        baseline["sandbox_profile"]["revision"] = json!(2);
        two = body.clone();
        two["sandbox_profile"]["revision"] = json!(3);
    } else {
        two["agent"]["permissions"] = json!({"services":["calendar","files"]});
    }
    f.send("outside", "POST", BOTS, &baseline, &unique(), 201)
        .await;
    grants.calendar.store(true, SeqCst);
    f.send("outside", "POST", BOTS, &two, &unique(), 403).await;
    grants.calendar.store(false, SeqCst);
    let reads = grants.reads.load(SeqCst);
    grants.unavailable.store(true, SeqCst);
    for who in ["browser", "token"] {
        f.send(who, "POST", BOTS, &body, &unique(), 201).await;
    }
    assert_eq!(reads, grants.reads.load(SeqCst));
    assert_eq!(grants.writes.load(SeqCst), 0);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn management_inline_creation_checks_every_resolved_service_before_writes() {
    exercise_scope(false).await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn management_named_creation_checks_the_pinned_sandbox_and_skips_replay() {
    exercise_scope(true).await;
}
