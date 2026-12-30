use std::sync::Arc;

use cma_platform::profiles::authoring::AuthoringCatalog;

use crate::sandbox::agent_access_catalog::{RequestableCatalog, RequestableCatalogSource};
use crate::{Caller, SubjectId};

use super::{ProfileCapacityBounds, ProfilePage};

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
        bounds: ProfileCapacityBounds,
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

    pub fn authorize(&self, caller: &Caller) -> Result<(), ProfileAuthoringError> {
        self.inner.authorize(caller)
    }

    pub fn authorize_catalog(&self, caller: &Caller) -> Result<(), ProfileAuthoringError> {
        self.inner.authorize_catalog(caller)
    }

    pub fn bounds(&self, caller: &Caller) -> Result<ProfileCapacityBounds, ProfileAuthoringError> {
        self.inner.bounds(caller)
    }

    pub async fn requestable_services(
        &self,
        caller: &Caller,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Option<RequestableCatalog>, ProfileAuthoringError> {
        self.inner.requestable_services(caller, credential).await
    }

    pub async fn services(
        &self,
        caller: &Caller,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Vec<AuthoringServiceEntry>, ProfileAuthoringError> {
        self.inner.services(caller, credential).await
    }

    pub async fn skills(
        &self,
        caller: &Caller,
        query: SkillCatalogQuery,
        credential: Option<&AuthoringCredential>,
    ) -> Result<ProfilePage<AuthoringSkillEntry>, ProfileAuthoringError> {
        self.inner.skills(caller, query, credential).await
    }

    pub async fn resolve_repository(
        &self,
        caller: &Caller,
        request: RepositoryRequest,
    ) -> Result<RepositoryResolution, ProfileAuthoringError> {
        self.inner.resolve_repository(caller, request).await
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
