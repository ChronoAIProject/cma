//! The owner's public view of a Sandbox: the GET's Pause eligibility and the
//! Pause POST, composed as the hierarchy routes serve them.
use super::super::native_suspension_tests::FencedNativeFixture;
use super::*;
use axum::body::{to_bytes, Body};
use axum::http::{Method, Request, StatusCode};
use layer1_public::rest::{hierarchy_router, HierarchyState};
use layer1_public::AuthenticatedSubject;
use layer2_core::profiles::store::InMemoryProfileStore;
use layer2_core::sandbox::{
    FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxPolicy, SandboxPolicySource,
    SandboxService, WorkspaceService,
};
use layer2_core::{Authorization, Capability, StoreError};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt as _;

/// The deployment default: automatic inactivity pause is disabled.
pub(super) struct AutomaticPauseOff(pub(super) SandboxPolicy);

#[async_trait::async_trait]
impl SandboxPolicySource for AutomaticPauseOff {
    async fn current_sandbox_policy(&self) -> Result<SandboxPolicy, StoreError> {
        Ok(self.0.clone())
    }

    async fn automatic_pause_allowed(&self, _now: &str) -> Result<bool, StoreError> {
        Ok(false)
    }
}

/// GET the Sandbox, then POST its Pause, as its owner. Returns the GET body
/// and the Pause status.
pub(super) async fn public_pause(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
) -> (serde_json::Value, StatusCode) {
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
    let request = |method: Method, path: String, key: Option<String>| {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(key) = key {
            request = request.header("Idempotency-Key", key);
        }
        let mut request = request.body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(sandbox.owner.clone()));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        tokio::time::timeout(Duration::from_secs(10), app.clone().oneshot(request))
    };
    let path = format!("/api/v1/sandboxes/{}", sandbox.id);
    let shown = request(Method::GET, path.clone(), None).await;
    let shown = shown.expect("GET is never held by a transaction").unwrap();
    assert_eq!(shown.status(), StatusCode::OK);
    let body = to_bytes(shown.into_body(), 1 << 20).await.unwrap();
    let key = format!("roster-pause-{}", uuid::Uuid::new_v4().simple());
    let paused = request(Method::POST, format!("{path}/pause"), Some(key)).await;
    let paused = paused
        .expect("Pause is never held by a transaction")
        .unwrap();
    (serde_json::from_slice(&body).unwrap(), paused.status())
}

/// The GET withholds Pause and the POST is refused without changing the
/// stored Sandbox.
pub(super) async fn assert_public_pause_refused(fixture: &FencedNativeFixture, id: &SandboxId) {
    let before = fixture.stored(id).await;
    let (shown, paused) = public_pause(fixture, &before).await;
    assert_ne!(shown["status"], "active", "{shown}");
    assert_eq!(shown["lifecycle"]["pause"]["allowed"], false, "{shown}");
    assert_ne!(paused, StatusCode::ACCEPTED);
    let after = fixture.stored(id).await;
    assert_eq!(
        (after.status, after.revision),
        (before.status, before.revision)
    );
}

/// The first GET that offers Pause is followed by an accepted Pause.
pub(super) async fn assert_public_pause_admitted(fixture: &FencedNativeFixture, id: &SandboxId) {
    let active = fixture.stored(id).await;
    let (shown, paused) = public_pause(fixture, &active).await;
    assert_eq!(shown["status"], "active", "{shown}");
    assert_eq!(shown["lifecycle"]["pause"]["allowed"], true, "{shown}");
    assert_eq!(paused, StatusCode::ACCEPTED);
    assert_eq!(fixture.stored(id).await.status, SandboxStatus::Pausing);
}
