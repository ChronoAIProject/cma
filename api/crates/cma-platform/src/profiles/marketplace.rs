use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::ids::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};

use super::{
    AgentProfile, AgentProfileRevision, ProfileCapacityBounds, ProfileVisibility, SandboxProfile,
    SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRevision,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum MarketplaceKind {
    Agent,
    Workspace,
    Sandbox,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceLocator {
    Agent(AgentProfileId),
    Workspace(WorkspaceProfileId),
    Sandbox(SandboxProfileId),
}

impl MarketplaceLocator {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::rules::marketplace_locator_kind_rule(self, result)))]
    pub fn kind(&self) -> MarketplaceKind {
        match self {
            Self::Agent(_) => MarketplaceKind::Agent,
            Self::Workspace(_) => MarketplaceKind::Workspace,
            Self::Sandbox(_) => MarketplaceKind::Sandbox,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::rules::marketplace_locator_id_rule(self, result)))]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Agent(id) => id.as_str(),
            Self::Workspace(id) => id.as_str(),
            Self::Sandbox(id) => id.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceQuery {
    pub kind: Option<MarketplaceKind>,
    pub text: Option<String>,
    pub cursor: Option<String>,
    pub limit: u16,
}

impl Default for MarketplaceQuery {
    fn default() -> Self {
        Self {
            kind: None,
            text: None,
            cursor: None,
            limit: 50,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct MarketplaceSummary {
    pub kind: MarketplaceKind,
    pub id: String,
    pub name: String,
    pub description: String,
    pub owner_display: String,
    pub latest_revision: u32,
    pub published_at: String,
    pub uses_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplacePage {
    pub items: Vec<MarketplaceSummary>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ResolvedProfileName {
    pub kind: MarketplaceKind,
    pub id: String,
    pub revision: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketplaceRevision {
    Agent(AgentProfileRevision),
    Workspace(WorkspaceProfileRevision),
    Sandbox(SandboxProfileRevision),
}

impl MarketplaceRevision {
    // formal: core — Project the exact kind and coordinates from the decoded revision. | rules::marketplace_revision_address
    pub(super) fn address(&self) -> (MarketplaceKind, &str, u32, &str) {
        use crate::rules::{marketplace_revision_address, MarketplaceRevisionAddress};
        let address = match self {
            Self::Agent(revision) => MarketplaceRevisionAddress::Agent(
                &revision.profile_id,
                revision.revision,
                &revision.published_at,
            ),
            Self::Workspace(revision) => MarketplaceRevisionAddress::Workspace(
                &revision.profile_id,
                revision.revision,
                &revision.published_at,
            ),
            Self::Sandbox(revision) => MarketplaceRevisionAddress::Sandbox(
                &revision.profile_id,
                revision.revision,
                &revision.published_at,
            ),
        };
        marketplace_revision_address(address)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfileRevision {
    /// Internal ownership evidence used to compute caller-relative trust.
    pub owner: SubjectId,
    pub name: String,
    pub revision: MarketplaceRevision,
}

impl ResolvedProfileRevision {
    // formal: core — Name the same decoded Marketplace revision and retain its display name. | rules::marketplace_revision_address
    pub fn resolved_name(&self) -> ResolvedProfileName {
        let (kind, id, revision, _) = self.revision.address();
        ResolvedProfileName {
            kind,
            id: id.to_owned(),
            revision,
            name: self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceEntry {
    /// Internal ownership evidence used to compute caller-relative trust.
    pub owner: SubjectId,
    pub summary: MarketplaceSummary,
    pub revision: MarketplaceRevision,
    pub resolved_profiles: Vec<ResolvedProfileName>,
    pub resolved_revisions: Vec<ResolvedProfileRevision>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkedProfile {
    Agent(AgentProfile),
    Workspace(WorkspaceProfile),
    Sandbox(SandboxProfile),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustConfirmation {
    pub commands_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MarketplaceError {
    #[error("marketplace is disabled")]
    Disabled,
    #[error("profile not found")]
    NotFound,
    #[error("profile cannot be changed by this subject")]
    Forbidden,
    #[error("profile has no published revision")]
    Unpublished,
    #[error("profile validation failed: {0}")]
    Validation(String),
    #[error("public profile validation failed: {0}")]
    PublicValues(super::ProfileError),
    #[error("trust confirmation required for digest {commands_digest}")]
    TrustConfirmationRequired { commands_digest: String },
    #[error("invalid marketplace page")]
    InvalidPage,
    #[error("marketplace store unavailable: {0}")]
    Unavailable(String),
    #[error("stored marketplace data is not usable: {0}")]
    Corrupt(String),
}

#[async_trait]
pub trait MarketplaceStore: Send + Sync {
    async fn list_marketplace(
        &self,
        query: &MarketplaceQuery,
    ) -> Result<MarketplacePage, MarketplaceError>;
    async fn read_marketplace(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<MarketplaceEntry, MarketplaceError>;
    async fn set_profile_visibility(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        visibility: ProfileVisibility,
        updated_at: String,
        bounds: ProfileCapacityBounds,
        scanner: &dyn super::PublicValueScanner,
    ) -> Result<(), MarketplaceError>;
    async fn fork_profile(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        revision: u32,
        now: String,
    ) -> Result<ForkedProfile, MarketplaceError>;
}

pub struct MarketplaceService<S> {
    store: Arc<S>,
    enabled: bool,
}

impl<S: MarketplaceStore> MarketplaceService<S> {
    // formal: no decision — Store the supplied marketplace store and enabled flag.
    pub fn new(store: Arc<S>, enabled: bool) -> Self {
        Self { store, enabled }
    }

    // formal: core — Check the proved rollout flag before listing the store. | rules::require_marketplace_enabled
    pub async fn list(
        &self,
        query: &MarketplaceQuery,
    ) -> Result<MarketplacePage, MarketplaceError> {
        self.require_enabled()?;
        self.store.list_marketplace(query).await
    }

    // formal: core — Check the proved rollout flag before reading the selected Profile. | rules::require_marketplace_enabled
    pub async fn read(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<MarketplaceEntry, MarketplaceError> {
        self.require_enabled()?;
        self.store.read_marketplace(locator).await
    }

    // formal: core — Check the proved rollout flag before invoking the fork port. | rules::require_marketplace_enabled
    pub async fn fork(
        &self,
        owner: &SubjectId,
        locator: &MarketplaceLocator,
        revision: u32,
        now: String,
    ) -> Result<ForkedProfile, MarketplaceError> {
        self.require_enabled()?;
        self.store.fork_profile(owner, locator, revision, now).await
    }

    // formal: core — Apply the proved rollout gate to the service flag. | rules::require_marketplace_enabled
    fn require_enabled(&self) -> Result<(), MarketplaceError> {
        crate::rules::require_marketplace_enabled(self.enabled, MarketplaceError::Disabled)
    }
}

// formal: core — Apply the exact trust rule to the owner and consumer IDs and the original revision digests. | rules::marketplace_trust
pub fn require_trust_confirmation(
    owner: &SubjectId,
    consumer: &SubjectId,
    has_commands_or_environment: bool,
    revision_digest: &str,
    confirmed_digest: Option<&str>,
) -> Result<Option<TrustConfirmation>, MarketplaceError> {
    crate::rules::marketplace_trust(
        owner.as_str(),
        consumer.as_str(),
        has_commands_or_environment,
        revision_digest,
        confirmed_digest,
    )
    .map(|confirmed| {
        confirmed.map(|digest| TrustConfirmation {
            commands_digest: digest.to_string(),
        })
    })
    .map_err(|digest| MarketplaceError::TrustConfirmationRequired {
        commands_digest: digest.to_string(),
    })
}
