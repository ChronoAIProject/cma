use super::{
    AgentProfile, AgentProfileRevision, MarketplaceError, MarketplaceKind, MarketplaceLocator,
    MarketplaceRevision, MarketplaceSummary, ProfileStoreError, ProfileVisibility, SandboxProfile,
    SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRevision,
};
use cma_kit_mongo::unsigned;
use cma_types::{StoreError, SubjectId};
use mongodb::bson::{Bson, Document};
use mongodb::Collection;
use std::{collections::BTreeMap, sync::RwLock};

use super::default_profiles::SYSTEM_OWNER;
use crate::rules::{
    marketplace_author_display, marketplace_public_row_visible,
    marketplace_publication_metadata_matches, profile_publication_revision,
};

#[async_trait::async_trait]
pub trait MarketplaceReadBackend: Sync {
    const SCHEMA_VERSION: i64;

    fn collections(&self) -> MarketplaceCollections<'_>;
    fn held_default_profiles(&self) -> &RwLock<Vec<String>>;
    fn require_version(document: &Document) -> Result<(), String>;
    fn read_agent(document: &Document) -> Result<AgentProfile, ProfileStoreError>;
    fn read_workspace(document: &Document) -> Result<WorkspaceProfile, ProfileStoreError>;
    fn read_sandbox(document: &Document) -> Result<SandboxProfile, ProfileStoreError>;
    fn read_agent_revision(document: &Document) -> Result<AgentProfileRevision, ProfileStoreError>;
    fn read_workspace_revision(
        document: &Document,
    ) -> Result<WorkspaceProfileRevision, ProfileStoreError>;
    fn read_sandbox_revision(
        document: &Document,
    ) -> Result<SandboxProfileRevision, ProfileStoreError>;
    async fn public_display_names(
        &self,
        database: &str,
        subjects: &[String],
    ) -> Result<BTreeMap<String, String>, StoreError>;
}

pub struct MarketplaceCollections<'a> {
    pub agent: [&'a Collection<Document>; 2],
    pub workspace: [&'a Collection<Document>; 2],
    pub sandbox: [&'a Collection<Document>; 2],
}

#[derive(Clone, Copy)]
pub(super) struct ProfileCollections<'a> {
    pub kind: MarketplaceKind,
    pub profiles: &'a Collection<Document>,
    pub revisions: &'a Collection<Document>,
}

// formal: core — Select the aggregate and revision collection together for the requested kind. | rules::marketplace_collection_pair
pub(super) fn collections_for_kind<B: MarketplaceReadBackend>(
    store: &B,
    kind: MarketplaceKind,
) -> ProfileCollections<'_> {
    let collections = store.collections();
    let [profiles, revisions] = crate::rules::marketplace_collection_pair(
        kind,
        collections.agent,
        collections.workspace,
        collections.sandbox,
    );
    ProfileCollections {
        kind,
        profiles,
        revisions,
    }
}

// formal: core — Route the locator's proved kind through the same collection pair selection. | rules::marketplace_collection_pair
pub(super) fn collections_for_locator<'a, B: MarketplaceReadBackend>(
    store: &'a B,
    locator: &MarketplaceLocator,
) -> ProfileCollections<'a> {
    collections_for_kind(store, locator.kind())
}

pub(super) enum StoredProfile {
    Agent(AgentProfile),
    Workspace(WorkspaceProfile),
    Sandbox(SandboxProfile),
}

impl StoredProfile {
    // formal: no decision — Return the unchanged kind of the decoded variant.
    pub(super) fn kind(&self) -> MarketplaceKind {
        match self {
            Self::Agent(_) => MarketplaceKind::Agent,
            Self::Workspace(_) => MarketplaceKind::Workspace,
            Self::Sandbox(_) => MarketplaceKind::Sandbox,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Agent(profile) => profile.id.as_str(),
            Self::Workspace(profile) => profile.id.as_str(),
            Self::Sandbox(profile) => profile.id.as_str(),
        }
    }

    pub fn owner(&self) -> &SubjectId {
        match self {
            Self::Agent(profile) => &profile.owner,
            Self::Workspace(profile) => &profile.owner,
            Self::Sandbox(profile) => &profile.owner,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Agent(profile) => &profile.name,
            Self::Workspace(profile) => &profile.name,
            Self::Sandbox(profile) => &profile.name,
        }
    }

    pub fn description(&self) -> &str {
        match self {
            Self::Agent(profile) => &profile.description,
            Self::Workspace(profile) => &profile.description,
            Self::Sandbox(profile) => &profile.description,
        }
    }

    pub fn internal(&self) -> bool {
        match self {
            Self::Agent(profile) => profile.internal,
            Self::Workspace(profile) => profile.internal,
            Self::Sandbox(profile) => profile.internal,
        }
    }

    pub fn visibility(&self) -> ProfileVisibility {
        match self {
            Self::Agent(profile) => profile.visibility,
            Self::Workspace(profile) => profile.visibility,
            Self::Sandbox(profile) => profile.visibility,
        }
    }

    pub fn retired_at(&self) -> Option<&String> {
        match self {
            Self::Agent(profile) => profile.retired_at.as_ref(),
            Self::Workspace(profile) => profile.retired_at.as_ref(),
            Self::Sandbox(profile) => profile.retired_at.as_ref(),
        }
    }

    pub fn uses_count(&self) -> u64 {
        match self {
            Self::Agent(profile) => profile.uses_count,
            Self::Workspace(profile) => profile.uses_count,
            Self::Sandbox(profile) => profile.uses_count,
        }
    }
}

pub(super) enum StoredRevision {
    Agent(AgentProfileRevision),
    Workspace(WorkspaceProfileRevision),
    Sandbox(SandboxProfileRevision),
}

impl StoredRevision {
    // formal: no decision — Return the unchanged kind of the decoded variant.
    pub(super) fn kind(&self) -> MarketplaceKind {
        match self {
            Self::Agent(_) => MarketplaceKind::Agent,
            Self::Workspace(_) => MarketplaceKind::Workspace,
            Self::Sandbox(_) => MarketplaceKind::Sandbox,
        }
    }

    pub fn revision(&self) -> u32 {
        match self {
            Self::Agent(revision) => revision.revision,
            Self::Workspace(revision) => revision.revision,
            Self::Sandbox(revision) => revision.revision,
        }
    }

    pub fn published_at(&self) -> &str {
        match self {
            Self::Agent(revision) => &revision.published_at,
            Self::Workspace(revision) => &revision.published_at,
            Self::Sandbox(revision) => &revision.published_at,
        }
    }

    pub fn into_marketplace(self) -> MarketplaceRevision {
        match self {
            Self::Agent(revision) => MarketplaceRevision::Agent(revision),
            Self::Workspace(revision) => MarketplaceRevision::Workspace(revision),
            Self::Sandbox(revision) => MarketplaceRevision::Sandbox(revision),
        }
    }
}

pub(super) fn decode_profile<B: MarketplaceReadBackend>(
    kind: MarketplaceKind,
    document: &Document,
) -> Result<StoredProfile, MarketplaceError> {
    let profile = match kind {
        MarketplaceKind::Agent => {
            StoredProfile::Agent(B::read_agent(document).map_err(store_error)?)
        }
        MarketplaceKind::Workspace => {
            StoredProfile::Workspace(B::read_workspace(document).map_err(store_error)?)
        }
        MarketplaceKind::Sandbox => {
            StoredProfile::Sandbox(B::read_sandbox(document).map_err(store_error)?)
        }
    };
    Ok(profile)
}

pub(super) fn decode_revision<B: MarketplaceReadBackend>(
    kind: MarketplaceKind,
    document: &Document,
) -> Result<StoredRevision, MarketplaceError> {
    let revision = match kind {
        MarketplaceKind::Agent => {
            StoredRevision::Agent(B::read_agent_revision(document).map_err(store_error)?)
        }
        MarketplaceKind::Workspace => {
            StoredRevision::Workspace(B::read_workspace_revision(document).map_err(store_error)?)
        }
        MarketplaceKind::Sandbox => {
            StoredRevision::Sandbox(B::read_sandbox_revision(document).map_err(store_error)?)
        }
    };
    Ok(revision)
}

#[derive(Clone)]
pub(super) struct PublicationMetadata {
    pub revision: u32,
    pub published_at: Option<String>,
}

// formal: core — Decode the original BSON fields, apply the revision bounds, and require publication time exactly when a revision exists. | rules::marketplace_publication_metadata_matches
pub(super) fn publication_metadata<B: MarketplaceReadBackend>(
    document: &Document,
) -> Result<PublicationMetadata, MarketplaceError> {
    B::require_version(document).map_err(MarketplaceError::Corrupt)?;
    let revision = document
        .get_i64("last_revision")
        .map_err(|error| MarketplaceError::Corrupt(error.to_string()))
        .and_then(|value| {
            unsigned(value, "last profile revision").map_err(MarketplaceError::Corrupt)
        })
        .and_then(|value| {
            profile_publication_revision(value).ok_or_else(|| {
                MarketplaceError::Corrupt("last profile revision is too large".into())
            })
        })?;
    let published_at = match document.get("latest_published_at") {
        Some(Bson::String(value)) => Some(value.clone()),
        Some(Bson::Null) => None,
        Some(value) => {
            return Err(MarketplaceError::Corrupt(format!(
                "latest publication time has unexpected value {value}"
            )))
        }
        None => {
            return Err(MarketplaceError::Corrupt(
                "profile has no latest publication time".into(),
            ))
        }
    };
    if !marketplace_publication_metadata_matches(revision, published_at.as_deref()) {
        return Err(MarketplaceError::Corrupt(
            "profile revision and publication time disagree".into(),
        ));
    }
    Ok(PublicationMetadata {
        revision,
        published_at,
    })
}

// formal: core — Require an exact public row and a published revision before producing the existing author label and public fields. | rules::marketplace_public_row_visible
pub(super) fn marketplace_summary<B: MarketplaceReadBackend>(
    kind: MarketplaceKind,
    document: &Document,
    authors: &BTreeMap<String, String>,
) -> Result<MarketplaceSummary, MarketplaceError> {
    let profile = decode_profile::<B>(kind, document)?;
    if !marketplace_public_row_visible(
        profile.internal(),
        profile.visibility().as_str(),
        profile.retired_at().is_some(),
    ) {
        return Err(MarketplaceError::Corrupt(
            "marketplace query returned a hidden profile".into(),
        ));
    }
    let publication = publication_metadata::<B>(document)?;
    let published_at = crate::rules::require_bound_profile(
        publication.published_at,
        "public profile has no published revision",
    )
    .map_err(|reason| MarketplaceError::Corrupt(reason.into()))?;
    Ok(MarketplaceSummary {
        kind,
        id: profile.id().to_string(),
        name: profile.name().to_string(),
        description: profile.description().to_string(),
        owner_display: marketplace_author_display(
            authors.get(profile.owner().as_str()).map(String::as_str),
            profile.owner().as_str(),
            SYSTEM_OWNER,
        )
        .to_string(),
        latest_revision: publication.revision,
        published_at,
        uses_count: profile.uses_count(),
    })
}

// formal: core — Refuse the exact Profile ID when it is in the observed hold roster. | rules::id_already_seen
pub(super) fn refuse_held_profile<B: MarketplaceReadBackend>(
    store: &B,
    id: &str,
) -> Result<(), MarketplaceError> {
    let held = store
        .held_default_profiles()
        .read()
        .expect("default Profile holds");
    let ids: Vec<_> = held.iter().map(String::as_str).collect();
    if crate::rules::id_already_seen(&ids, id) {
        return Err(MarketplaceError::NotFound);
    }
    Ok(())
}

// formal: core — Check the exact hold set, apply the public Profile filter and decode the returned profile. | rules::marketplace_public_lookup_values
pub(super) async fn find_public_profile<B: MarketplaceReadBackend>(
    store: &B,
    target: ProfileCollections<'_>,
    id: &str,
) -> Result<(Document, StoredProfile), MarketplaceError> {
    refuse_held_profile(store, id)?;
    let document = target
        .profiles
        .find_one(super::lookup::marketplace_public_filter(id))
        .await
        .map_err(driver_error)?
        .ok_or(MarketplaceError::NotFound)?;
    let profile = decode_profile::<B>(target.kind, &document)?;
    Ok((document, profile))
}

// formal: core — Look up the same identifier and signed revision before decoding the returned row. | rules::profile_revision_lookup_key
pub(super) async fn find_revision<B: MarketplaceReadBackend>(
    target: ProfileCollections<'_>,
    id: &str,
    revision: u32,
) -> Result<StoredRevision, MarketplaceError> {
    let document = target
        .revisions
        .find_one(super::lookup::profile_revision_lookup_filter(id, revision))
        .await
        .map_err(driver_error)?
        .ok_or(MarketplaceError::NotFound)?;
    decode_revision::<B>(target.kind, &document)
}

pub(super) fn fork_name(source: &str) -> String {
    let mut name = String::new();
    for character in source.chars() {
        if name.len() + character.len_utf8() > 75 {
            break;
        }
        name.push(character);
    }
    name.push_str(" copy");
    name
}

pub(super) fn store_error(error: ProfileStoreError) -> MarketplaceError {
    match error {
        ProfileStoreError::NotFound => MarketplaceError::NotFound,
        ProfileStoreError::Validation(error) => MarketplaceError::Validation(error.code.into()),
        ProfileStoreError::Unavailable(message) => MarketplaceError::Unavailable(message),
        ProfileStoreError::Corrupt(message) => MarketplaceError::Corrupt(message),
        ProfileStoreError::Duplicate => {
            MarketplaceError::Unavailable("generated profile identifier already exists".into())
        }
        ProfileStoreError::Conflict => {
            MarketplaceError::Unavailable("profile changed during marketplace operation".into())
        }
        ProfileStoreError::ReferenceUnavailable => {
            MarketplaceError::Corrupt("published profile reference is unavailable".into())
        }
        ProfileStoreError::Protected => MarketplaceError::Forbidden,
    }
}

pub(super) fn driver_error(error: mongodb::error::Error) -> MarketplaceError {
    MarketplaceError::Unavailable(error.to_string())
}
