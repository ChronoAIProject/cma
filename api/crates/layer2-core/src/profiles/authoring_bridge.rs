use std::sync::Arc;

use cma_platform::profiles::authoring::AuthoringCatalog;

use crate::sandbox::agent_access_catalog::{RequestableCatalog, RequestableCatalogSource};
use crate::SubjectId;

pub use cma_platform::profiles::authoring::{
    AuthoringCredential, AuthoringServiceEntry, AuthoringSkillEntry, AuthoringSourceError,
    ProfileAuthoringError, ProfileAuthoringSource, RepositoryRequest, RepositoryResolution,
    SkillCatalogQuery, DEFAULT_SKILL_PAGE_SIZE, MAX_SKILL_PAGE_SIZE, MAX_SKILL_VERSIONS,
};

type PlatformAuthoring =
    cma_platform::profiles::authoring::ProfileAuthoringService<RequestableCatalog>;

/// Preserve the Core catalog source API while delegating authoring to Platform.
pub struct ProfileAuthoringService {
    inner: Arc<PlatformAuthoring>,
}

impl ProfileAuthoringService {
    pub fn new(
        bounds: super::ProfileCapacityBounds,
        source: Arc<dyn ProfileAuthoringSource>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: PlatformAuthoring::new(bounds, source),
        })
    }

    pub fn with_requestable_catalog(
        mut self: Arc<Self>,
        source: Arc<dyn RequestableCatalogSource>,
    ) -> Arc<Self> {
        let this = Arc::get_mut(&mut self)
            .expect("catalog configuration precedes authoring service sharing");
        PlatformAuthoring::set_requestable_catalog(&mut this.inner, Arc::new(Catalog(source)));
        self
    }
}

impl std::ops::Deref for ProfileAuthoringService {
    type Target = PlatformAuthoring;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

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
