//! Private, immutable profile creation under freshly verified selected-owner authority.
use super::*;
use cma_types::resource_access::ResourceOwner;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum ProfileCreationError {
    #[error("profile creation is forbidden")]
    Forbidden,
    #[error("the creation key already names a different profile")]
    Conflict,
    #[error(transparent)]
    Invalid(#[from] ProfileError),
    #[error(transparent)]
    Store(#[from] ProfileStoreError),
}

pub struct PrivateSandboxProfileInput {
    pub name: String,
    pub description: String,
    pub content: SandboxProfileContent,
    pub availability: SandboxProfileAvailability,
}

/// The three aggregate stores used by private profile creation.
pub trait ProfileCreationStore:
    AgentProfileStore + WorkspaceProfileStore + SandboxProfileStore
{
}

impl<T: AgentProfileStore + WorkspaceProfileStore + SandboxProfileStore> ProfileCreationStore
    for T
{
}

/// Authority validated by the serving application before an owned profile is created.
pub trait ProfileCreationAuthority: Sync {
    fn authorized_owner(&self) -> Result<&ResourceOwner, ProfileCreationError>;
}

/// Published revisions are immutable; their containing profile stays private.
/// A deterministic ID lets a durable setup resume between draft insertion and publication.
pub struct PrivateProfileCreationService {
    store: Arc<dyn ProfileCreationStore>,
    bounds: ProfileCapacityBounds,
    scanner: Arc<dyn PublicValueScanner>,
}
impl PrivateProfileCreationService {
    // formal: no decision — Construct the service from the supplied bounds, store and scanner.
    pub fn new(
        store: Arc<dyn ProfileCreationStore>,
        bounds: ProfileCapacityBounds,
        scanner: Arc<dyn PublicValueScanner>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            bounds,
            scanner,
        })
    }

    /// Keep the caller's validation settings when selecting a store for one operation.
    // formal: no decision — Retain the existing bounds and scanner when binding a new store.
    pub fn with_store(&self, store: Arc<dyn ProfileCreationStore>) -> Arc<Self> {
        Self::new(store, self.bounds, Arc::clone(&self.scanner))
    }

    pub async fn create_agent(
        &self,
        authority: &impl ProfileCreationAuthority,
        key: &str,
        name: String,
        description: String,
        content: AgentProfileContent,
    ) -> Result<AgentProfileRevision, ProfileCreationError> {
        let owner = authority.authorized_owner()?;
        let id = crate::AgentProfileId(profile_id(owner, "agp", key)?);
        self.create_agent_with_id(owner_subject(owner), id, name, description, content, false)
            .await
    }

    /// Create the private revision for a caller that has already been
    /// authenticated by the enclosing service.  This is used by the inline
    /// Agent Manager facade, where the user never manages a profile resource.
    pub async fn create_agent_for_owner(
        &self,
        owner: &crate::SubjectId,
        key: &str,
        name: String,
        description: String,
        content: AgentProfileContent,
    ) -> Result<AgentProfileRevision, ProfileCreationError> {
        let id = private_agent_profile_id(owner, key)?;
        self.create_agent_with_id(owner, id, name, description, content, true)
            .await
    }

    // Open proof — Draft and immutable revision replay must match the same input, with original store refusal order.
    async fn create_agent_with_id(
        &self,
        owner: &crate::SubjectId,
        id: crate::AgentProfileId,
        name: String,
        description: String,
        content: AgentProfileContent,
        internal: bool,
    ) -> Result<AgentProfileRevision, ProfileCreationError> {
        let now = crate::now_rfc3339();
        let profile = AgentProfile {
            internal,
            id: id.clone(),
            owner: owner.clone(),
            name,
            description,
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: content,
            draft_version: 1,
            created_at: now.clone(),
            updated_at: now,
            retired_at: None,
        };
        profile.validate()?;

        match self.store.create_agent_profile(profile.clone()).await {
            Ok(()) | Err(ProfileStoreError::Duplicate) => {}
            Err(error) => return Err(error.into()),
        }
        let stored = self
            .store
            .agent_profile(&id)
            .await?
            .ok_or(ProfileStoreError::NotFound)?;
        if stored.owner != profile.owner
            || stored.internal != profile.internal
            || stored.name != profile.name
            || stored.description != profile.description
            || stored.visibility != ProfileVisibility::Private
            || stored.forked_from.is_some()
            || stored.draft != profile.draft
            || stored.draft_version != 1
            || stored.retired_at.is_some()
        {
            return Err(ProfileCreationError::Conflict);
        }
        let revision = self
            .store
            .ensure_initial_agent_profile(&stored, crate::now_rfc3339())
            .await?;
        if revision.profile_id != id
            || revision.revision != 1
            || revision.content != profile.draft
            || revision.digest != content_digest(&profile.draft)?
        {
            return Err(ProfileCreationError::Conflict);
        }
        Ok(revision)
    }

    pub async fn create_workspace(
        &self,
        authority: &impl ProfileCreationAuthority,
        key: &str,
        name: String,
        description: String,
        content: WorkspaceProfileContent,
    ) -> Result<WorkspaceProfileRevision, ProfileCreationError> {
        let owner = authority.authorized_owner()?;
        let id = crate::WorkspaceProfileId(profile_id(owner, "wkp", key)?);
        self.create_workspace_with_id(owner_subject(owner), id, name, description, content, false)
            .await
    }

    pub async fn create_workspace_for_owner(
        &self,
        owner: &crate::SubjectId,
        key: &str,
        name: String,
        description: String,
        content: WorkspaceProfileContent,
    ) -> Result<WorkspaceProfileRevision, ProfileCreationError> {
        let id = private_workspace_profile_id(owner, key)?;
        self.create_workspace_with_id(owner, id, name, description, content, true)
            .await
    }

    // Open proof — Draft and immutable revision replay must match the same input, with original store refusal order.
    async fn create_workspace_with_id(
        &self,
        owner: &crate::SubjectId,
        id: crate::WorkspaceProfileId,
        name: String,
        description: String,
        content: WorkspaceProfileContent,
        internal: bool,
    ) -> Result<WorkspaceProfileRevision, ProfileCreationError> {
        let now = crate::now_rfc3339();
        let profile = WorkspaceProfile {
            internal,
            id: id.clone(),
            owner: owner.clone(),
            name,
            description,
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: content,
            draft_version: 1,
            created_at: now.clone(),
            updated_at: now,
            retired_at: None,
        };
        profile.validate()?;
        references::validate_agent_references(
            self.store.as_ref(),
            self.store.as_ref(),
            owner,
            None,
            &profile.draft.agent_profiles,
        )
        .await
        .map_err(|e| e.error)?;
        match self.store.create_workspace_profile(profile.clone()).await {
            Ok(()) | Err(ProfileStoreError::Duplicate) => {}
            Err(error) => return Err(error.into()),
        }
        let stored = self
            .store
            .workspace_profile(&id)
            .await?
            .ok_or(ProfileStoreError::NotFound)?;
        if stored.owner != profile.owner
            || stored.internal != profile.internal
            || stored.name != profile.name
            || stored.description != profile.description
            || stored.visibility != ProfileVisibility::Private
            || stored.forked_from.is_some()
            || stored.draft != profile.draft
            || stored.draft_version != 1
            || stored.retired_at.is_some()
        {
            return Err(ProfileCreationError::Conflict);
        }
        let revision = self
            .store
            .ensure_initial_workspace_profile(&stored, crate::now_rfc3339())
            .await?;
        if revision.profile_id != id
            || revision.revision != 1
            || revision.content != profile.draft
            || revision.digest != content_digest(&profile.draft)?
        {
            return Err(ProfileCreationError::Conflict);
        }
        Ok(revision)
    }

    pub async fn create_sandbox(
        &self,
        authority: &impl ProfileCreationAuthority,
        key: &str,
        name: String,
        description: String,
        content: SandboxProfileContent,
    ) -> Result<SandboxProfileRevision, ProfileCreationError> {
        self.create_sandbox_configured(
            authority,
            key,
            PrivateSandboxProfileInput {
                name,
                description,
                content,
                availability: SandboxProfileAvailability::default(),
            },
        )
        .await
    }

    pub async fn create_sandbox_configured(
        &self,
        authority: &impl ProfileCreationAuthority,
        key: &str,
        input: PrivateSandboxProfileInput,
    ) -> Result<SandboxProfileRevision, ProfileCreationError> {
        let owner = authority.authorized_owner()?;
        let id = crate::SandboxProfileId(profile_id(owner, "sbp", key)?);
        self.create_sandbox_configured_with_id(owner_subject(owner), id, input, false)
            .await
    }

    pub async fn create_sandbox_for_owner(
        &self,
        owner: &crate::SubjectId,
        key: &str,
        name: String,
        description: String,
        content: SandboxProfileContent,
    ) -> Result<SandboxProfileRevision, ProfileCreationError> {
        self.create_sandbox_configured_for_owner(
            owner,
            key,
            PrivateSandboxProfileInput {
                name,
                description,
                content,
                availability: SandboxProfileAvailability::default(),
            },
        )
        .await
    }

    pub async fn create_sandbox_configured_for_owner(
        &self,
        owner: &crate::SubjectId,
        key: &str,
        input: PrivateSandboxProfileInput,
    ) -> Result<SandboxProfileRevision, ProfileCreationError> {
        let id = private_sandbox_profile_id(owner, key)?;
        self.create_sandbox_configured_with_id(owner, id, input, true)
            .await
    }

    // Open proof — Draft and immutable revision replay must match the same input, with original store refusal order.
    async fn create_sandbox_configured_with_id(
        &self,
        owner: &crate::SubjectId,
        id: crate::SandboxProfileId,
        input: PrivateSandboxProfileInput,
        internal: bool,
    ) -> Result<SandboxProfileRevision, ProfileCreationError> {
        let PrivateSandboxProfileInput {
            name,
            description,
            content,
            availability,
        } = input;
        let now = crate::now_rfc3339();
        let profile = SandboxProfile {
            internal,
            availability,
            id: id.clone(),
            owner: owner.clone(),
            name,
            description,
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: content,
            draft_version: 1,
            created_at: now.clone(),
            updated_at: now,
            retired_at: None,
        };
        profile.validate(self.bounds)?;
        references::validate_workspace_references(
            self.store.as_ref(),
            self.store.as_ref(),
            owner,
            None,
            &profile.draft.workspace_profiles,
        )
        .await
        .map_err(|e| e.error)?;
        match self.store.create_sandbox_profile(profile.clone()).await {
            Ok(()) | Err(ProfileStoreError::Duplicate) => {}
            Err(error) => return Err(error.into()),
        }
        let stored = self
            .store
            .sandbox_profile(&id)
            .await?
            .ok_or(ProfileStoreError::NotFound)?;
        if stored.availability != profile.availability
            || stored.owner != profile.owner
            || stored.internal != profile.internal
            || stored.name != profile.name
            || stored.description != profile.description
            || stored.visibility != ProfileVisibility::Private
            || stored.forked_from.is_some()
            || stored.draft != profile.draft
            || stored.draft_version != 1
            || stored.retired_at.is_some()
        {
            return Err(ProfileCreationError::Conflict);
        }
        let revision = self
            .store
            .ensure_initial_sandbox_profile(
                &stored,
                crate::now_rfc3339(),
                self.bounds,
                self.scanner.as_ref(),
            )
            .await?;
        if revision.profile_id != id
            || revision.revision != 1
            || revision.content != profile.draft
            || revision.digest != content_digest(&profile.draft)?
        {
            return Err(ProfileCreationError::Conflict);
        }
        Ok(revision)
    }
}
// formal: no decision — Read the subject directly from either owner variant.
fn owner_subject(owner: &ResourceOwner) -> &crate::SubjectId {
    match owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject,
    }
}
// Open proof — Check the actual creation-key bytes and characters before encoding the owner namespace.
fn profile_id(
    owner: &ResourceOwner,
    kind: &str,
    key: &str,
) -> Result<String, ProfileCreationError> {
    if key.is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
        return Err(ProfileError::new("invalid_creation_key", "key").into());
    }
    let digest = content_digest(&("private-owned-profile-v1", owner, kind, key))?;
    Ok(format!("{kind}_{}", &digest[..32]))
}

/// Predict the private Agent profile ID used by initial publication.
pub fn private_agent_profile_id(
    owner: &crate::SubjectId,
    key: &str,
) -> Result<crate::AgentProfileId, ProfileCreationError> {
    profile_id_for_owner(owner, "agp", key).map(crate::AgentProfileId)
}

/// Predict the private Workspace profile ID used by initial publication.
pub fn private_workspace_profile_id(
    owner: &crate::SubjectId,
    key: &str,
) -> Result<crate::WorkspaceProfileId, ProfileCreationError> {
    profile_id_for_owner(owner, "wkp", key).map(crate::WorkspaceProfileId)
}

/// Predict the private Sandbox profile ID used by initial publication.
pub fn private_sandbox_profile_id(
    owner: &crate::SubjectId,
    key: &str,
) -> Result<crate::SandboxProfileId, ProfileCreationError> {
    profile_id_for_owner(owner, "sbp", key).map(crate::SandboxProfileId)
}

// Open proof — Check the actual creation-key bytes and characters before encoding the owner subject.
fn profile_id_for_owner(
    owner: &crate::SubjectId,
    kind: &str,
    key: &str,
) -> Result<String, ProfileCreationError> {
    if key.is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
        return Err(ProfileError::new("invalid_creation_key", "key").into());
    }
    let digest = content_digest(&("private-owned-profile-v1", owner, kind, key))?;
    Ok(format!("{kind}_{}", &digest[..32]))
}
