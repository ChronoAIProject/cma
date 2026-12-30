use std::sync::Arc;

use crate::{Caller, Capability};

use super::super::{ProfileCapacityBounds, ProfileError, ProfilePage, WorkspaceLocation};
use super::{
    validation, AuthoringCredential, AuthoringServiceEntry, AuthoringSkillEntry,
    AuthoringSourceError, ProfileAuthoringSource, RepositoryRequest, RepositoryResolution,
    SkillCatalogQuery,
};

/// Owner-scoped catalog source provided by the serving application.
#[async_trait::async_trait]
pub trait AuthoringCatalog<Catalog>: Send + Sync {
    async fn requestable_catalog(
        &self,
        owner: &crate::SubjectId,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Catalog, ProfileAuthoringError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProfileAuthoringError {
    #[error("profile authoring is forbidden")]
    Forbidden,
    #[error("owner catalog access is forbidden")]
    CatalogForbidden,
    #[error("profile authoring query is invalid")]
    InvalidQuery,
    #[error(transparent)]
    InvalidRepository(#[from] ProfileError),
    #[error("repository is absent or inaccessible")]
    RepositoryNotFound,
    #[error("repository reference is absent")]
    ReferenceNotFound,
    #[error("profile service catalog is unavailable")]
    ServicesUnavailable,
    #[error("profile skill catalog is unavailable")]
    SkillsUnavailable,
    #[error("skill catalog access requires service authorization")]
    SkillsAuthorizationRequired,
    #[error("repository verification is unavailable")]
    RepositoryUnavailable,
}

pub struct ProfileAuthoringService<Catalog> {
    bounds: ProfileCapacityBounds,
    source: Arc<dyn ProfileAuthoringSource>,
    requestable_catalog: Option<Arc<dyn AuthoringCatalog<Catalog>>>,
}

impl<Catalog> ProfileAuthoringService<Catalog> {
    // Open proof — Deployment capacity bounds are asserted before the service is constructed.
    pub fn new(
        bounds: ProfileCapacityBounds,
        source: Arc<dyn ProfileAuthoringSource>,
    ) -> Arc<Self> {
        assert!(
            bounds.min_cpu_millis > 0
                && bounds.min_cpu_millis <= bounds.max_cpu_millis
                && bounds.min_memory_mib > 0
                && bounds.min_memory_mib <= bounds.max_memory_mib,
            "profile authoring requires valid deployment capacity bounds"
        );
        Arc::new(Self {
            bounds,
            source,
            requestable_catalog: None,
        })
    }

    // Open proof — Arc uniqueness must hold before setting the catalog source.
    pub fn with_requestable_catalog(
        mut self: Arc<Self>,
        catalog: Arc<dyn AuthoringCatalog<Catalog>>,
    ) -> Arc<Self> {
        Self::set_requestable_catalog(&mut self, catalog);
        self
    }

    // Open proof — Arc uniqueness must hold before setting the catalog source.
    pub fn set_requestable_catalog(
        service: &mut Arc<Self>,
        catalog: Arc<dyn AuthoringCatalog<Catalog>>,
    ) {
        Arc::get_mut(service)
            .expect("catalog configuration precedes authoring service sharing")
            .requestable_catalog = Some(catalog);
    }

    // Open proof — Caller capability lookup decides the profile-management refusal.
    pub fn authorize(&self, caller: &Caller) -> Result<(), ProfileAuthoringError> {
        caller
            .require(Capability::ManageOwnProfiles)
            .map_err(|_| ProfileAuthoringError::Forbidden)
    }

    // Open proof — Caller capability lookup accepts either of the catalog permissions.
    pub fn authorize_catalog(&self, caller: &Caller) -> Result<(), ProfileAuthoringError> {
        caller
            .require(Capability::UseOwnSandboxes)
            .or_else(|_| caller.require(Capability::ManageOwnProfiles))
            .map_err(|_| ProfileAuthoringError::CatalogForbidden)
    }

    // Open proof — Capability lookup must refuse before projecting the deployment bounds.
    pub fn bounds(&self, caller: &Caller) -> Result<ProfileCapacityBounds, ProfileAuthoringError> {
        self.authorize(caller)?;
        Ok(self.bounds)
    }

    // Open proof — Optional source selection follows catalog authorization and maps the catalog failure.
    pub async fn requestable_services(
        &self,
        caller: &Caller,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Option<Catalog>, ProfileAuthoringError> {
        self.authorize_catalog(caller)?;
        let Some(source) = &self.requestable_catalog else {
            return Ok(None);
        };
        source
            .requestable_catalog(&caller.subject, credential)
            .await
            .map(Some)
            .map_err(|_| ProfileAuthoringError::ServicesUnavailable)
    }

    // Open proof — Catalog entry validation and sorted response order remain to be proved.
    pub async fn services(
        &self,
        caller: &Caller,
        credential: Option<&AuthoringCredential>,
    ) -> Result<Vec<AuthoringServiceEntry>, ProfileAuthoringError> {
        self.authorize_catalog(caller)?;
        let mut entries = self
            .source
            .services(&caller.subject, credential)
            .await
            .map_err(|_| ProfileAuthoringError::ServicesUnavailable)?;
        if !validation::services(&entries) {
            return Err(ProfileAuthoringError::ServicesUnavailable);
        }
        entries.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(entries)
    }

    // Open proof — Query validation and source error mapping precede validation of the returned page.
    pub async fn skills(
        &self,
        caller: &Caller,
        query: SkillCatalogQuery,
        credential: Option<&AuthoringCredential>,
    ) -> Result<ProfilePage<AuthoringSkillEntry>, ProfileAuthoringError> {
        self.authorize_catalog(caller)?;
        if !validation::query(&query) {
            return Err(ProfileAuthoringError::InvalidQuery);
        }
        let page = self
            .source
            .skills(&caller.subject, &query, credential)
            .await
            .map_err(|error| match error {
                AuthoringSourceError::InvalidQuery(_) => ProfileAuthoringError::InvalidQuery,
                AuthoringSourceError::SkillsAuthorizationRequired => {
                    ProfileAuthoringError::SkillsAuthorizationRequired
                }
                _ => ProfileAuthoringError::SkillsUnavailable,
            })?;
        if !validation::skills(&page, &query) {
            return Err(ProfileAuthoringError::SkillsUnavailable);
        }
        Ok(page)
    }

    // Open proof — Repository validation, source failures and exact response provenance remain to be proved.
    pub async fn resolve_repository(
        &self,
        caller: &Caller,
        request: RepositoryRequest,
    ) -> Result<RepositoryResolution, ProfileAuthoringError> {
        self.authorize(caller)?;
        WorkspaceLocation::GitRepository {
            url: request.url.clone(),
            reference: request.reference.clone(),
        }
        .validate()?;
        if request.url.len() > 2048 || validation::repository_identity(&request.url).is_none() {
            return Err(ProfileError::new("invalid_repository", "location.url").into());
        }
        let resolved =
            self.source
                .resolve_repository(&request)
                .await
                .map_err(|error| match error {
                    AuthoringSourceError::RepositoryNotFound => {
                        ProfileAuthoringError::RepositoryNotFound
                    }
                    AuthoringSourceError::ReferenceNotFound => {
                        ProfileAuthoringError::ReferenceNotFound
                    }
                    _ => ProfileAuthoringError::RepositoryUnavailable,
                })?;
        if !validation::repository(&request, &resolved) {
            return Err(ProfileAuthoringError::RepositoryUnavailable);
        }
        Ok(resolved)
    }
}
