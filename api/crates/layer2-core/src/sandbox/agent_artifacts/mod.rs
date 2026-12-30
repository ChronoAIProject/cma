//! Explicitly published immutable Agent artifacts. No paths, URLs or runtime
//! homes can select content; resource grants authorize only this registry.

mod publication;
mod requests;
mod service;
mod types;
pub use publication::ArtifactPublication;
pub use requests::{
    AgentArtifactMetadata, ArtifactPageRequest, PublishAgentArtifact, MAX_ARTIFACT_PAGE,
};
pub use service::AgentArtifactService;
pub use types::*;
