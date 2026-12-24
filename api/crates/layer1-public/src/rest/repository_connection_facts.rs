//! Wire contract for the optional browser repository-access projection.
use layer2_core::{profiles::SandboxProfileRef, AgentId, LaunchId, SandboxId, WorkspaceId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{profiles_openapi_shapes::SandboxProfileReference, GitHubRepositoryNeed};

mod to_cma_connections;
pub use to_cma_connections::ConnectionTarget;
pub use to_cma_connections::GitHubBindingFacts;
pub use to_cma_connections::GitHubBindingState;
pub use to_cma_connections::GitHubConnectionActions;
pub use to_cma_connections::GitHubConnectionFacts;
pub use to_cma_connections::GitHubNewConnection;
pub use to_cma_connections::GitHubNewConnectionMode;
pub use to_cma_connections::RepositoryAccessProjection;
mod to_cma_sandbox_ops;
pub use to_cma_sandbox_ops::GitHubAssessment;
pub use to_cma_sandbox_ops::GitHubResourceCheckStatus;
pub use to_cma_sandbox_ops::GitHubScopeStatus;
mod to_cma_trigger;
pub use to_cma_trigger::GitHubAccountFact;
pub use to_cma_trigger::GitHubConnectionFact;
pub use to_cma_trigger::GitHubConnectionSource;
pub use to_cma_trigger::GitHubConnectionState;
pub use to_cma_trigger::GitHubInventoryFacts;
pub use to_cma_trigger::GitHubInventoryStatus;

#[derive(utoipa::OpenApi)]
#[openapi(components(schemas(RepositoryAccessProjection)))]
struct RepositoryAccessSchema;

pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    RepositoryAccessSchema::openapi()
}

#[cfg(test)]
#[path = "repository_connection_facts_tests.rs"]
mod tests;
