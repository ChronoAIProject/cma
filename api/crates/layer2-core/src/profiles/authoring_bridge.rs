use std::sync::Arc;

use cma_platform::profiles::authoring::AuthoringCatalog;

use crate::sandbox::agent_access_catalog::{RequestableCatalog, RequestableCatalogSource};
use crate::SubjectId;

pub use cma_platform::profiles::authoring::{
    AuthoringCredential, AuthoringServiceEntry, AuthoringSkillEntry, AuthoringSourceError,
    ProfileAuthoringError, ProfileAuthoringSource, RepositoryRequest, RepositoryResolution,
    SkillCatalogQuery, DEFAULT_SKILL_PAGE_SIZE, MAX_SKILL_PAGE_SIZE, MAX_SKILL_VERSIONS,
};

pub type ProfileAuthoringService =
    cma_platform::profiles::authoring::ProfileAuthoringService<RequestableCatalog>;

struct Catalog(Arc<dyn RequestableCatalogSource>);

#[async_trait::async_trait]
impl AuthoringCatalog<RequestableCatalog> for Catalog {
    async fn requestable_catalog(
        &self,
        owner: &SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<RequestableCatalog, ProfileAuthoringError> {
        self.0
            .requestable_catalog(owner, credential)
            .await
            .map_err(|_| ProfileAuthoringError::ServicesUnavailable)
    }
}

pub fn with_requestable_catalog(
    service: Arc<ProfileAuthoringService>,
    source: Arc<dyn RequestableCatalogSource>,
) -> Arc<ProfileAuthoringService> {
    service.with_requestable_catalog(Arc::new(Catalog(source)))
}
