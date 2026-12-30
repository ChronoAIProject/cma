use async_trait::async_trait;

use crate::{ServiceId, SkillId, SubjectId};

use super::ProfilePage;

mod credential;
mod service;
mod validation;
pub use credential::AuthoringCredential;
pub use service::{AuthoringCatalog, ProfileAuthoringError, ProfileAuthoringService};

pub const DEFAULT_SKILL_PAGE_SIZE: u16 = 20;
pub const MAX_SKILL_PAGE_SIZE: u16 = 50;
pub const MAX_SKILL_VERSIONS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthoringServiceEntry {
    pub id: ServiceId,
    pub catalog_id: Option<String>,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthoringSkillEntry {
    pub id: SkillId,
    pub name: String,
    pub description: Option<String>,
    pub versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCatalogQuery {
    pub query: String,
    pub limit: u16,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryRequest {
    pub url: String,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryResolution {
    pub url: String,
    pub reference: Option<String>,
    pub default_branch: String,
    pub commit_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthoringSourceError {
    #[error("authoring source unavailable: {0}")]
    Unavailable(String),
    #[error("authoring source returned invalid data: {0}")]
    InvalidResponse(String),
    #[error("authoring query is invalid: {0}")]
    InvalidQuery(String),
    #[error("skill catalog access requires service authorization")]
    SkillsAuthorizationRequired,
    #[error("repository is absent or inaccessible")]
    RepositoryNotFound,
    #[error("repository reference is absent")]
    ReferenceNotFound,
}

/// Read-only authoring sources; owner authority never appears in returned values.
#[async_trait]
pub trait ProfileAuthoringSource: Send + Sync {
    async fn services(
        &self,
        owner: &SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Vec<AuthoringServiceEntry>, AuthoringSourceError>;

    async fn skills(
        &self,
        owner: &SubjectId,
        query: &SkillCatalogQuery,
        credential: Option<&AuthoringCredential>,
    ) -> Result<ProfilePage<AuthoringSkillEntry>, AuthoringSourceError>;

    async fn resolve_repository(
        &self,
        request: &RepositoryRequest,
    ) -> Result<RepositoryResolution, AuthoringSourceError>;
}
