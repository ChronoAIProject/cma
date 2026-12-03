//! A Create publishes its pinned Agent roster with the Sandbox, so the first
//! GET that offers Pause is also the first moment Pause can be admitted.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::*;
use crate::sandbox::{LiveAgentRegistry, SandboxReconciler};
use crate::store::MongoProfileStore;
use layer2_core::sandbox::store::{
    AgentStore, PageRequest, SandboxLifecycleCommand, SandboxLifecycleCommandDisposition,
    SandboxLifecycleCommandResult, SandboxLifecycleCommandStore, SandboxStoreError, WorkspaceStore,
};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentService, AgentStatus, SandboxPolicy, SandboxPolicySource, Workspace,
    WorkspaceStatus,
};
use layer2_core::{StoreError, DEFAULT_AGENT_PROFILE_ID};
use mongodb::bson::{doc, Document};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// The deployment default: automatic inactivity pause is disabled.
struct AutomaticPauseOff(SandboxPolicy);

#[async_trait::async_trait]
impl SandboxPolicySource for AutomaticPauseOff {
    async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, StoreError> {
        Ok(self.0.clone())
    }

    async fn automatic_pause_allowed(&self, _now: &str) -> Result<bool, StoreError> {
        Ok(false)
    }
}

/// A real Create of the default Workspace Profile, which pins one Agent.
async fn provisioned(fixture: &FencedNativeFixture) -> (Sandbox, Workspace) {
    let created = fixture.create_with_default_profile_agent().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    let workspaces = fixture
        .store
        .list_workspaces(&active.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    let [workspace] = workspaces.as_slice() else {
        panic!("Create publishes exactly its default Workspace: {workspaces:?}");
    };
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    let pinned = &workspace.profile.content.agent_profiles;
    assert_eq!(pinned.len(), 1);
    assert_eq!(pinned[0].id.as_str(), DEFAULT_AGENT_PROFILE_ID);
    (active, workspace.clone())
}

async fn admitted(fixture: &FencedNativeFixture, sandbox: &Sandbox) -> Vec<Agent> {
    let page = fixture
        .store
        .list_agents(&sandbox.owner, &PageRequest::default())
        .await
        .unwrap();
    assert!(page.next.is_none());
    page.items
        .into_iter()
        .filter(|agent| agent.sandbox_id == sandbox.id)
        .collect()
}

fn assert_pinned_default(agents: &[Agent], workspace: &Workspace) {
    let [agent] = agents else {
        panic!("exactly the pinned default Agent is admitted: {agents:?}");
    };
    assert_eq!(agent.workspace_id, workspace.id);
    assert_eq!(agent.origin, AgentOrigin::WorkspaceProfile { index: 0 });
    assert_eq!(agent.profile.id.as_str(), DEFAULT_AGENT_PROFILE_ID);
}

/// Composed as production does: the same adapter offers the capabilities
/// both Create and reconciliation record in a slot's admission identity.
async fn profile_agents(fixture: &FencedNativeFixture) -> Arc<AgentService> {
    let database = fixture.database();
    let profiles = MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap();
    let adapter = fixture.adapter(NATIVE_POOL_FIXTURE_IMAGE);
    AgentService::new(
        fixture.store.clone(),
        Arc::new(profiles),
        Arc::new(LiveAgentRegistry::default()),
        crate::sandbox::runtime_capabilities(adapter.capabilities()),
    )
}

fn owner_pause(sandbox: &Sandbox) -> SandboxLifecycleCommand {
    SandboxLifecycleCommand::pause(
        sandbox.id.clone(),
        sandbox.owner.clone(),
        layer2_core::now_rfc3339(),
        None,
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn create_publishes_the_pinned_roster_before_the_first_eligible_pause() {
    use axum::body::{to_bytes, Body};
    use axum::http::{Method, Request, StatusCode};
    use layer1_public::rest::{hierarchy_router, HierarchyState};
    use layer1_public::AuthenticatedSubject;
    use layer2_core::profiles::store::InMemoryProfileStore;
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxService, WorkspaceService,
    };
    use layer2_core::{Authorization, Capability};
    use tower::ServiceExt as _;

    // No reconciler is composed and automatic pause is disabled: only the
    // Create publication can have admitted the pinned Agent.
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    let database = fixture.database();
    let profiles = Arc::new(InMemoryProfileStore::default());
    let service = SandboxService::with_policy_source(
        fixture.store.clone(),
        profiles.clone(),
        Arc::new(AutomaticPauseOff(fixture.policy())),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let operations = crate::store::operation::MongoOperationStore::open_for_test(
        database.client(),
        database.name(),
    )
    .await
    .unwrap();
    let app = hierarchy_router(HierarchyState::new(
        service,
        WorkspaceService::new(fixture.store.clone(), profiles),
        HierarchyReadService::new(fixture.store.clone()),
        Arc::new(operations),
    ));
    let request = |method: Method, path: String, key: Option<&str>| {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        let mut request = request.body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(active.owner.clone()));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        app.clone().oneshot(request)
    };

    let shown = request(
        Method::GET,
        format!("/api/v1/sandboxes/{}", active.id),
        None,
    )
    .await
    .unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(shown.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(body["status"], "active");
    assert_eq!(body["lifecycle"]["pause"]["allowed"], true);

    let paused = request(
        Method::POST,
        format!("/api/v1/sandboxes/{}/pause", active.id),
        Some("pause-at-first-eligible-get"),
    )
    .await
    .unwrap();
    let status = paused.status();
    let body = to_bytes(paused.into_body(), 65536).await.unwrap();
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let pausing = fixture.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(
        pausing.in_flight_operation().unwrap().op_kind,
        MajorOpKind::PauseSandbox
    );
    let agents = admitted(&fixture, &active).await;
    assert_pinned_default(&agents, &workspace);
    // Startup waits for the revived Sandbox; Pause preserves it.
    assert_eq!(agents[0].status, AgentStatus::Starting);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn a_pinned_slot_is_admitted_once_across_create_and_reconciliation() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    let published = admitted(&fixture, &active).await;
    assert_pinned_default(&published, &workspace);
    assert_eq!(published[0].status, AgentStatus::Starting);

    // Reconciliation retries the same slot identity and replays it.
    let agents = profile_agents(&fixture).await;
    for _ in 0..2 {
        assert_eq!(
            agents.reconcile_profile_agents(&active.id).await.unwrap(),
            0
        );
    }
    let retried = admitted(&fixture, &active).await;
    assert_pinned_default(&retried, &workspace);
    assert_eq!(retried[0].id, published[0].id);
    fixture.finish().await;
}

/// Model a Sandbox the previous release published without its roster.
async fn without_roster(fixture: &FencedNativeFixture, sandbox: &Sandbox) {
    let database = fixture.database();
    let agents = admitted(fixture, sandbox).await;
    let ids = agents
        .iter()
        .map(|agent| agent.id.as_str())
        .collect::<Vec<_>>();
    let filter = doc! {"sandbox_id": sandbox.id.as_str()};
    for collection in ["agents", "worktrees"] {
        database
            .collection::<Document>(collection)
            .delete_many(filter.clone())
            .await
            .unwrap();
    }
    database
        .collection::<Document>("agent_log")
        .delete_many(doc! {"agent_id": {"$in": ids}})
        .await
        .unwrap();
    assert!(admitted(fixture, sandbox).await.is_empty());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reconciliation_completes_a_published_roster_while_automatic_pause_is_off() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, workspace) = provisioned(&fixture).await;
    without_roster(&fixture, &active).await;
    let store = &fixture.store;

    // The incomplete roster is the refusal an owner Pause reports as 503.
    assert_eq!(
        store.schedule_sandbox_lifecycle(owner_pause(&active)).await,
        Err(SandboxStoreError::Conflict)
    );

    let reconciler = SandboxReconciler::new(
        store.clone(),
        fixture.adapter(NATIVE_POOL_FIXTURE_IMAGE),
        Arc::new(AutomaticPauseOff(fixture.policy())),
        "test".into(),
    )
    .with_profile_agents(profile_agents(&fixture).await);
    let now = SystemTime::now();
    for tick in 0..16 {
        reconciler
            .run_due(now + Duration::from_secs(tick * 15))
            .await
            .unwrap();
        if !admitted(&fixture, &active).await.is_empty() {
            break;
        }
    }
    assert_pinned_default(&admitted(&fixture, &active).await, &workspace);
    // Disabled inactivity maintenance still pauses nothing on its own.
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );

    let SandboxLifecycleCommandResult::Accepted(outcome) = store
        .schedule_sandbox_lifecycle(owner_pause(&active))
        .await
        .unwrap()
    else {
        panic!("the complete roster admits the owner Pause");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Pausing);
    fixture.finish().await;
}
