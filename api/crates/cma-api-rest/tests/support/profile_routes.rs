use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use cma_api_rest::{
    rest::{profiles_router, ProfileRoutePolicy, ProfilesState},
    AuthenticatedSubject,
};
use layer2_core::{
    profiles::{InMemoryProfileStore, ProfileCapacityBounds, PublicValueTestScanner},
    ActivityQuery, ActivityRecord, ActivityService, ActivityStore, Authorization, Capability,
    OperationClaim, OperationReservation, OperationStore, Page, PlatformSettings,
    PlatformSettingsService, PlatformSettingsStore, StoreError, StoredPlatformSettings, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

type OperationKey = (String, String, String);
type OperationValue = ([u8; 32], Option<Vec<u8>>);

#[derive(Default)]
struct Operations(Mutex<HashMap<OperationKey, OperationValue>>);

fn operation_key(claim: &OperationClaim) -> OperationKey {
    (
        claim.subject().to_string(),
        claim.operation().to_owned(),
        claim.key().to_owned(),
    )
}

#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, claim: &OperationClaim) -> Result<OperationReservation, StoreError> {
        let key = operation_key(claim);
        let mut records = self.0.lock().unwrap();
        match records.get(&key) {
            Some((fingerprint, _)) if fingerprint != claim.fingerprint() => {
                Ok(OperationReservation::FingerprintMismatch)
            }
            Some((_, Some(outcome))) => Ok(OperationReservation::Complete(outcome.clone())),
            Some((_, None)) => Ok(OperationReservation::Pending),
            None => {
                records.insert(key, (*claim.fingerprint(), None));
                Ok(OperationReservation::Acquired)
            }
        }
    }

    async fn complete(&self, claim: &OperationClaim, outcome: Vec<u8>) -> Result<(), StoreError> {
        let mut records = self.0.lock().unwrap();
        let record = records
            .get_mut(&operation_key(claim))
            .ok_or_else(|| StoreError::Malformed("missing fixture claim".into()))?;
        if record.0 != *claim.fingerprint() {
            return Err(StoreError::Malformed("fixture fingerprint changed".into()));
        }
        record.1 = Some(outcome);
        Ok(())
    }
}

struct Settings(Mutex<StoredPlatformSettings>);

#[async_trait::async_trait]
impl PlatformSettingsStore for Settings {
    async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn replace_audited(
        &self,
        _: u64,
        _: &PlatformSettings,
        _: &layer2_core::PlatformSettingChanges,
        _: &ActivityRecord,
    ) -> Result<StoredPlatformSettings, StoreError> {
        Err(StoreError::Malformed(
            "fixture settings are read-only".into(),
        ))
    }
}

struct Activity;

#[async_trait::async_trait]
impl ActivityStore for Activity {
    async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(vec![], None))
    }
}

fn router(marketplace_enabled: bool) -> Router {
    let mut settings = PlatformSettings::default();
    settings.marketplace.enabled = marketplace_enabled;
    let settings = Arc::new(PlatformSettingsService::new(
        Arc::new(Settings(Mutex::new(StoredPlatformSettings {
            revision: 0,
            changes: Default::default(),
            settings,
        }))),
        ActivityService::new(Arc::new(Activity)),
    ));
    profiles_router(ProfilesState::new(
        Arc::new(InMemoryProfileStore::default()),
        Arc::new(Operations::default()),
        settings,
        ProfileRoutePolicy {
            capacity_bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 4000,
                min_memory_mib: 256,
                max_memory_mib: 8192,
            },
            public_value_scanner: Arc::new(PublicValueTestScanner([])),
        },
    ))
}

async fn call(
    router: &Router,
    method: Method,
    path: &str,
    body: Option<Value>,
    subject: &str,
    capabilities: &[Capability],
    key: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(path);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    let mut request = builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(SubjectId::new(subject)));
    request
        .extensions_mut()
        .insert(Authorization::new(capabilities.iter().cloned()));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

const MANAGE: &[Capability] = &[Capability::ManageOwnProfiles];
const CONSUME: &[Capability] = &[Capability::UseOwnSandboxes];

async fn change(
    router: &Router,
    method: Method,
    path: &str,
    body: Option<Value>,
    key: &str,
) -> (StatusCode, Value) {
    call(router, method, path, body, "owner", MANAGE, Some(key)).await
}

fn agent_body() -> Value {
    json!({"name":"Original", "description":"Original description",
        "content":{"model":"gpt-5.2-codex","thinking_effort":"high","permission_level":"guarded","skills":[],"system_prompt":"Be exact."}})
}

fn workspace_body() -> Value {
    json!({"name":"Original", "description":"Original description",
        "content":{"location":{"type":"directory","name":"sample"},"name":"sample","setup_commands":[],"agent_profiles":[]}})
}

fn sandbox_body() -> Value {
    json!({"name":"Original","description":"Original description",
        "content":{"cpu_millis":1000,"memory_mib":1024,"nyxid_services":[],"agent_provider":"codex","model_access":"chronoai_managed","max_workspaces":4,"max_agents_per_workspace":4,"workspace_profiles":[],"software_install_commands":[],"environment_variables":[]}})
}

#[tokio::test]
async fn public_profile_routes_keep_permissions_drafts_and_exact_revisions() {
    let router = router(true);
    for (kind, body) in [
        ("agent-profiles", agent_body()),
        ("workspace-profiles", workspace_body()),
        ("sandbox-profiles", sandbox_body()),
    ] {
        let collection = format!("/api/v1/{kind}");
        let (status, created) = change(
            &router,
            Method::POST,
            &collection,
            Some(body.clone()),
            "create",
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {created}");
        let path = format!("{collection}/{}", created["id"].as_str().unwrap());
        let (status, refusal) = call(
            &router,
            Method::GET,
            &format!("{collection}?limit=invalid"),
            None,
            "owner",
            &[],
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(refusal["code"], "forbidden");
        let (status, refusal) = call(
            &router,
            Method::GET,
            &format!("{path}/revisions?limit=invalid"),
            None,
            "other",
            MANAGE,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(refusal["code"], "profile_not_found");
        let mut update =
            json!({"draft_version":1,"description":"Changed","content":body["content"]});
        if kind == "sandbox-profiles" {
            update["availability"] =
                json!({"warmup_enabled":false,"warmup_count":4,"always_keep_alive":true});
        }
        let (status, saved) = change(&router, Method::PUT, &path, Some(update), "update").await;
        assert_eq!(status, StatusCode::OK, "{kind}: {saved}");
        assert_eq!(saved["draft_version"], 2);
        assert_eq!(saved["name"], "Original");
        assert_eq!(saved["description"], "Changed");
        let (status, saved) = change(
            &router,
            Method::PUT,
            &path,
            Some(json!({"draft_version":2,"name":"Renamed","content":body["content"]})),
            "rename",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{kind}: {saved}");
        assert_eq!(saved["name"], "Renamed");
        assert_eq!(saved["description"], "Changed");
        if kind == "sandbox-profiles" {
            assert_eq!(
                saved["availability"],
                json!({"warmup_enabled":false,"warmup_count":4,"always_keep_alive":true})
            );
        }
        let (status, refused) = change(
            &router,
            Method::PUT,
            &path,
            Some(json!({"draft_version":u64::MAX,"content":body["content"]})),
            "overflow",
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(refused["code"], "profile_version_conflict");
        let (status, revision) = change(
            &router,
            Method::POST,
            &format!("{path}/revisions"),
            Some(json!({"draft_version":3})),
            "publish",
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{kind}: {revision}");
        assert_eq!(revision["revision"], 1);
        let exact = format!("{path}/revisions/1");
        assert_eq!(
            call(
                &router,
                Method::GET,
                &exact,
                None,
                "consumer",
                CONSUME,
                None
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&router, Method::GET, &exact, None, "owner", CONSUME, None).await,
            (StatusCode::OK, revision.clone())
        );
        assert_eq!(
            change(
                &router,
                Method::PUT,
                &format!("{path}/visibility"),
                Some(json!({"visibility":"public"})),
                "visibility"
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(
                &router,
                Method::GET,
                &exact,
                None,
                "consumer",
                CONSUME,
                None
            )
            .await,
            (StatusCode::OK, revision)
        );
    }
}

#[tokio::test]
async fn public_marketplace_routes_keep_admission_fork_and_reference_order() {
    let disabled = router(false);
    let invalid = "/api/v1/marketplace/not-a-kind?limit=0";
    let (status, refusal) = call(&disabled, Method::GET, invalid, None, "visitor", &[], None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refusal["code"], "marketplace_disabled");

    let enabled = router(true);
    let (status, refusal) = call(&enabled, Method::GET, invalid, None, "visitor", &[], None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refusal["code"], "invalid_profile_page");
    let (status, refusal) = call(
        &enabled,
        Method::GET,
        "/api/v1/marketplace/not-a-kind?limit=50",
        None,
        "visitor",
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(refusal["code"], "profile_not_found");

    let (status, profile) = change(
        &enabled,
        Method::POST,
        "/api/v1/agent-profiles",
        Some(agent_body()),
        "create",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = profile["id"].as_str().unwrap();
    let path = format!("/api/v1/agent-profiles/{id}");
    assert_eq!(
        change(
            &enabled,
            Method::POST,
            &format!("{path}/revisions"),
            Some(json!({"draft_version":1})),
            "publish"
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        change(
            &enabled,
            Method::PUT,
            &format!("{path}/visibility"),
            Some(json!({"visibility":"public"})),
            "visibility"
        )
        .await
        .0,
        StatusCode::OK
    );
    let fork = format!("/api/v1/marketplace/agent-profiles/{id}/fork");
    assert_eq!(
        call(
            &enabled,
            Method::POST,
            &fork,
            Some(json!({"revision":0})),
            "visitor",
            MANAGE,
            Some("zero")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, created) = call(
        &enabled,
        Method::POST,
        &fork,
        Some(json!({})),
        "visitor",
        MANAGE,
        Some("latest"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["forked_from"], json!({"id":id,"revision":1}));

    let mut workspace = workspace_body();
    workspace["content"]["agent_profiles"] = json!([
        {"id":"agp_00000000000000000000000000000000","revision":1},
        {"id":"wkp_default_v2","revision":1},
        {"id":"malformed","revision":2}
    ]);
    let (status, refusal) = change(
        &enabled,
        Method::POST,
        "/api/v1/workspace-profiles",
        Some(workspace),
        "agent-refs",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refusal["code"], "profile_reference_invalid");
    assert_eq!(refusal["path"], "content.agent_profiles[1]");

    let mut sandbox = sandbox_body();
    sandbox["content"]["workspace_profiles"] = json!([
        {"id":"wkp_00000000000000000000000000000000","revision":1},
        {"id":"agp_default_v2","revision":1},
        {"id":"malformed","revision":2}
    ]);
    let (status, refusal) = change(
        &enabled,
        Method::POST,
        "/api/v1/sandbox-profiles",
        Some(sandbox),
        "workspace-refs",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refusal["code"], "profile_reference_invalid");
    assert_eq!(refusal["path"], "content.workspace_profiles[1]");
}

#[tokio::test]
async fn public_marketplace_trust_uses_exact_nested_owner_and_revision() {
    let router = router(true);
    let mut workspace = workspace_body();
    workspace["content"]["setup_commands"] = json!(["git status --short"]);
    let (status, workspace) = change(
        &router,
        Method::POST,
        "/api/v1/workspace-profiles",
        Some(workspace),
        "trust-workspace",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let workspace_id = workspace["id"].as_str().unwrap();
    let (status, pinned_workspace) = change(
        &router,
        Method::POST,
        &format!("/api/v1/workspace-profiles/{workspace_id}/revisions"),
        Some(json!({"draft_version":1})),
        "trust-workspace-publish",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let mut sandbox = sandbox_body();
    sandbox["content"]["workspace_profiles"] = json!([{"id":workspace_id,"revision":1}]);
    let (status, sandbox) = change(
        &router,
        Method::POST,
        "/api/v1/sandbox-profiles",
        Some(sandbox),
        "trust-sandbox",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = sandbox["id"].as_str().unwrap();
    let path = format!("/api/v1/sandbox-profiles/{id}");
    let (status, revision) = change(
        &router,
        Method::POST,
        &format!("{path}/revisions"),
        Some(json!({"draft_version":1})),
        "trust-sandbox-publish",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        change(
            &router,
            Method::PUT,
            &format!("{path}/visibility"),
            Some(json!({"visibility":"public"})),
            "trust-public"
        )
        .await
        .0,
        StatusCode::OK
    );

    let marketplace = format!("/api/v1/marketplace/sandbox-profiles/{id}");
    let (status, owner) = call(&router, Method::GET, &marketplace, None, "owner", &[], None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(owner["trust"]["requires_confirmation"], false);
    let (status, visitor) = call(
        &router,
        Method::GET,
        &marketplace,
        None,
        "visitor",
        &[],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(visitor["trust"]["requires_confirmation"], true);
    assert_eq!(visitor["trust"]["commands_digest"], revision["digest"]);
    assert_eq!(
        visitor["resolved_revisions"][0]["revision"],
        pinned_workspace
    );
}
