use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::{OperationClaim, OperationReservation, OperationStore};
use layer3_adapter::agent_sandbox::NativePoolControl;
use layer3_adapter::HomeVolumeStore;
use serde_json::Value;
use tower::ServiceExt;

pub(super) struct Operations;

#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, _: &OperationClaim) -> Result<OperationReservation, StoreError> {
        Ok(OperationReservation::Acquired)
    }

    async fn complete(&self, _: &OperationClaim, _: Vec<u8>) -> Result<(), StoreError> {
        Ok(())
    }
}

pub(super) fn hierarchy_state(fixture: &Fixture) -> layer1_public::rest::HierarchyState {
    use layer1_public::rest::HierarchyState;
    use layer2_core::sandbox::{HierarchyReadService, WorkspaceService};
    HierarchyState::new(
        SandboxService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            fixture.harness.policy.clone(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(
            fixture.harness.store.clone(),
            Arc::new(InMemoryProfileStore::default()),
        ),
        HierarchyReadService::new(fixture.harness.store.clone()),
        Arc::new(Operations),
    )
}

async fn public_call(
    app: &Router,
    id: &SandboxId,
    method: Method,
    subject: &str,
    expected: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/sandboxes/{id}"))
        .header("Idempotency-Key", uuid::Uuid::new_v4().to_string())
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(SubjectId::new(subject)));
    request.extensions_mut().insert(Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

mod local_lifecycle_tests;

pub(super) mod k1_mongo;
