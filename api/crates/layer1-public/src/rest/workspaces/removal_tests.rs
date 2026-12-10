use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
};
use layer2_core::profiles::{
    AgentProvider, ModelAccess, ProfileVisibility, SandboxProfileContent, SandboxProfileSnapshot,
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::store::{SandboxStore, WorkspaceStore};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState,
    SandboxStatus, SandboxWorkState, TypedFailure, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::{
    Authorization, Capability, SandboxId, SandboxProfileId, SubjectId, WorkspaceId,
    WorkspaceProfileId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::super::instances_tests::prepare_recovery_tests::recovery_fixture;
use super::super::instances_tests::{fixture, publish_workspace_profile};
use crate::AuthenticatedSubject;

const NOW: &str = "2026-09-05T00:00:00Z";

#[tokio::test]
async fn workspace_prepare_recovery_api_refuses_unknown_outcome_without_writes() {
    let fixture = recovery_fixture().await;
    let id = WorkspaceId("wks_recovery".into());
    let mut failed = fixture.store.get_workspace(&id).await.unwrap().unwrap();
    let revision = failed.revision;
    failed.revision += 1;
    failed.failed = Some(TypedFailure {
        class: "workspace_prepare_outcome_unknown".into(),
        detail: "initialization cleanup was never verified".into(),
    });
    fixture
        .store
        .save_workspace(revision, failed.clone())
        .await
        .unwrap();
    let (status, media_type, problem) = send(
        &fixture.router,
        owner_request(
            Method::POST,
            "/api/v1/workspaces/wks_recovery/recover-prepare",
            None,
            Some("unknown-outcome"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(media_type, "application/problem+json");
    assert_eq!(problem["code"], "workspace_prepare_recovery_conflict");
    assert_eq!(
        fixture.store.get_workspace(&id).await.unwrap(),
        Some(failed)
    );
}

fn owner_request(
    method: Method,
    path: &str,
    body: Option<Value>,
    key: Option<&str>,
) -> Request<Body> {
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
        .insert(AuthenticatedSubject(SubjectId::new("owner")));
    request.extensions_mut().insert(Authorization::new([
        Capability::CreateSandbox,
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    request
}

async fn send(router: &axum::Router, request: Request<Body>) -> (StatusCode, String, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = to_bytes(response.into_body(), 1_048_576).await.unwrap();
    (
        status,
        content_type,
        serde_json::from_slice(&bytes).unwrap(),
    )
}

fn sandbox(id: &str, status: SandboxStatus) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId("owner".into()),
        name: id.replace('_', "-"),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_paused".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![],
            key_generation: 1,
            delivered: status == SandboxStatus::Active,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

fn workspace(parent: &Sandbox, id: &str, name: &str, status: WorkspaceStatus) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_paused".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: name.into() },
                name: name.into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: name.into(),
        path: format!("/home/cma/{name}"),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("c".repeat(40)),
        status,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: (status == WorkspaceStatus::Failed).then(|| TypedFailure {
            class: Workspace::REMOVAL_SANDBOX_PAUSED_CLASS.into(),
            detail: Workspace::PAUSED_REMOVAL_RECOVERY.into(),
        }),
        removed_at: None,
        revision: 1,
    }
}

#[tokio::test]
async fn delete_workspace_on_paused_sandbox_returns_409_sandbox_not_ready_without_resuming() {
    let f = fixture(10);
    let parent = sandbox("sbx_paused", SandboxStatus::Paused);
    let target = workspace(
        &parent,
        "wks_paused_target",
        "alpha",
        WorkspaceStatus::Ready,
    );
    let sibling = workspace(
        &parent,
        "wks_paused_sibling",
        "beta",
        WorkspaceStatus::Ready,
    );
    f.store.create_sandbox(parent.clone()).await.unwrap();
    f.store.create_workspace(target.clone()).await.unwrap();
    f.store.create_workspace(sibling.clone()).await.unwrap();

    let (status, content_type, body) = send(
        &f.router,
        owner_request(
            Method::DELETE,
            "/api/v1/workspaces/wks_paused_target",
            None,
            Some("delete-paused"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(content_type, "application/problem+json");
    assert_eq!(body["code"], "sandbox_not_ready");
    assert_eq!(body["detail"], Workspace::PAUSED_REMOVAL_RECOVERY);

    // Parent Sandbox stays Paused, target stays Ready, sibling untouched.
    assert_eq!(f.store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    assert_eq!(
        f.store.get_workspace(&target.id).await.unwrap(),
        Some(target)
    );
    assert_eq!(
        f.store.get_workspace(&sibling.id).await.unwrap(),
        Some(sibling)
    );
}

#[tokio::test]
async fn failed_paused_removal_surfaces_recovery_and_retries_after_resume_while_create_contract_stays_intact(
) {
    let f = fixture(10);
    let mut parent = sandbox("sbx_paused_retry", SandboxStatus::Paused);
    let failed = workspace(
        &parent,
        "wks_failed_remove",
        "gamma",
        WorkspaceStatus::Failed,
    );
    f.store.create_sandbox(parent.clone()).await.unwrap();
    f.store.create_workspace(failed.clone()).await.unwrap();

    // Owner read shows the durable failure with the exact recovery action.
    let (status, _, detail) = send(
        &f.router,
        owner_request(
            Method::GET,
            "/api/v1/workspaces/wks_failed_remove",
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["status"], "failed");
    assert_eq!(
        detail["failure"]["class"],
        Workspace::REMOVAL_SANDBOX_PAUSED_CLASS
    );
    assert_eq!(
        detail["failure"]["detail"],
        Workspace::PAUSED_REMOVAL_RECOVERY
    );
    assert_eq!(
        detail["failure"]["remediation"],
        Workspace::PAUSED_REMOVAL_RECOVERY
    );

    // Retrying Delete workspace while still Paused returns 409 sandbox_not_ready with guidance.
    let (status, _, problem) = send(
        &f.router,
        owner_request(
            Method::DELETE,
            "/api/v1/workspaces/wks_failed_remove",
            None,
            Some("delete-still-paused"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["code"], "sandbox_not_ready");
    assert_eq!(problem["detail"], Workspace::PAUSED_REMOVAL_RECOVERY);

    // After resuming Sandbox to Active, retrying Delete workspace succeeds with 202 Removing.
    parent.status = SandboxStatus::Active;
    parent.credential.delivered = true;
    parent.revision = 2;
    f.store.save_sandbox(1, parent).await.unwrap();

    let (status, _, admitted) = send(
        &f.router,
        owner_request(
            Method::DELETE,
            "/api/v1/workspaces/wks_failed_remove",
            None,
            Some("delete-after-resume"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(admitted["status"], "removing");
    assert!(admitted.get("failure").is_none());

    // Existing POST /sandboxes/{id}/workspaces 409 sandbox_not_ready detail stays unchanged.
    let unready = sandbox("sbx_unready_create", SandboxStatus::Provisioning);
    f.store.create_sandbox(unready).await.unwrap();
    let (profile_id, _) = publish_workspace_profile(
        &f.profiles,
        "wkp_create_check",
        "owner",
        ProfileVisibility::Private,
        "delta",
        vec![],
    )
    .await;

    let (status, _, create_problem) = send(
        &f.router,
        owner_request(
            Method::POST,
            "/api/v1/sandboxes/sbx_unready_create/workspaces",
            Some(json!({ "workspace_profile": { "id": profile_id, "revision": 1 } })),
            Some("create-unready"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(create_problem["code"], "sandbox_not_ready");
    assert_eq!(
        create_problem["detail"],
        "The operation conflicts with current resource state."
    );
}
