use std::time::{Duration, SystemTime};

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::Response,
};
use serde::Serialize;
use tokio::time::Instant;
use utoipa::ToSchema;

use super::{super::problems::ProblemDocument, AgentModelView};

mod to_cma_platform;
pub use to_cma_platform::AgentModelCatalogError;
pub use to_cma_platform::CatalogueSnapshot;
pub use to_cma_platform::CatalogueView;
pub use to_cma_platform::ModelRuntimeStatus;

pub const CATALOGUE_FRESHNESS: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CatalogueStatus {
    Fresh,
    Stale,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ModelRuntimeView {
    pub status: ModelRuntimeStatus,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum DiscoveryComponent {
    Authority,
    Catalogue,
    Runtime,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum DiscoveryReason {
    CatalogueUnavailable,
    CatalogueInvalidResponse,
    CatalogueTransientFailure,
    CredentialDenied,
    AuthorityUnavailable,
    AuthorityChanged,
    RuntimeRequestCapacityExhausted,
    RuntimeStreamCapacityExhausted,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ModelDiscoveryProblem {
    #[serde(flatten)]
    problem: ProblemDocument,
    #[serde(skip_serializing_if = "Option::is_none")]
    component: Option<DiscoveryComponent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason_code: Option<DiscoveryReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retryable: Option<bool>,
}

pub(super) fn catalogue_problem(error: AgentModelCatalogError) -> Response {
    use AgentModelCatalogError::*;
    use DiscoveryComponent::{Authority, Catalogue};
    use DiscoveryReason::*;
    let (component, reason_code, retryable) = match error {
        Unavailable => (Catalogue, CatalogueUnavailable, false),
        Transient => (Catalogue, CatalogueTransientFailure, true),
        InvalidResponse => (Catalogue, CatalogueInvalidResponse, false),
        AuthorityDenied => (Authority, CredentialDenied, false),
        AuthorityUnknown => (Authority, AuthorityUnavailable, true),
    };
    discovery_problem(component, reason_code, retryable)
}

pub(super) fn authority_changed() -> Response {
    discovery_problem(
        DiscoveryComponent::Authority,
        DiscoveryReason::AuthorityChanged,
        true,
    )
}

fn discovery_problem(
    component: DiscoveryComponent,
    reason_code: DiscoveryReason,
    retryable: bool,
) -> Response {
    let status = StatusCode::SERVICE_UNAVAILABLE;
    let mut body = super::super::problem_document(
        status,
        "instance-service-unavailable",
        "Model discovery could not verify the current catalogue.",
        "instance_service_unavailable",
    );
    annotate(&mut body, component, reason_code, retryable);
    response(status, body)
}

pub(super) fn runtime_capacity(capacity: layer2_core::sandbox::RuntimeCapacityError) -> Response {
    use layer2_core::sandbox::RuntimeCapacityError;
    let reason = match capacity {
        RuntimeCapacityError::Request => DiscoveryReason::RuntimeRequestCapacityExhausted,
        RuntimeCapacityError::Stream => DiscoveryReason::RuntimeStreamCapacityExhausted,
    };
    super::super::problems::runtime_capacity_annotated(capacity, |body| {
        annotate(body, DiscoveryComponent::Runtime, reason, true);
    })
}

fn annotate(
    body: &mut serde_json::Value,
    component: DiscoveryComponent,
    reason: DiscoveryReason,
    retryable: bool,
) {
    body["component"] = serde_json::json!(component);
    body["reason_code"] = serde_json::json!(reason);
    body["retryable"] = retryable.into();
}

fn response(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = super::super::problem_response(status, body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn fresh_catalogue_age_and_expiry_are_measured_from_fetch() {
        let snapshot = CatalogueSnapshot::fresh(Vec::new());
        assert_eq!(snapshot.project().unwrap().valid_for_seconds, 30);
        tokio::time::advance(Duration::from_secs(29)).await;
        let view = snapshot.project().unwrap();
        assert_eq!(view.age_seconds, 29);
        assert_eq!(view.valid_for_seconds, 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            snapshot.project().unwrap_err(),
            AgentModelCatalogError::Transient
        );
    }

    #[test]
    fn catalogue_validity_never_exceeds_known_credential_expiry() {
        let snapshot = CatalogueSnapshot::fresh(Vec::new())
            .with_expiry(Some(SystemTime::now() + Duration::from_secs(5)));
        assert!(snapshot.project().unwrap().valid_for_seconds <= 5);
        let expired = snapshot.with_expiry(Some(SystemTime::UNIX_EPOCH));
        assert_eq!(
            expired.project().unwrap_err(),
            AgentModelCatalogError::AuthorityDenied
        );
    }
}
