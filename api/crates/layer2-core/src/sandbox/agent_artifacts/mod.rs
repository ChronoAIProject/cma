//! Explicitly published immutable Agent artifacts. No paths, URLs or runtime
//! homes can select content; resource grants authorize only this registry.

mod admission;
mod publication;
mod service;
mod types;
pub use admission::has_artifact_capacity;
pub use cma_documents::agent_artifact_requests::{
    AgentArtifactMetadata, ArtifactPageRequest, PublishAgentArtifact, MAX_ARTIFACT_PAGE,
};
pub use publication::ArtifactPublication;
pub use service::AgentArtifactService;
pub use types::*;

impl From<cma_documents::agent_artifact_requests::InvalidAgentArtifactRequest>
    for crate::resource_access::ResourceAccessStoreError
{
    // formal: no decision — Preserve the service's existing Invalid error for all artifact request refusals.
    fn from(_: cma_documents::agent_artifact_requests::InvalidAgentArtifactRequest) -> Self {
        Self::Invalid
    }
}
