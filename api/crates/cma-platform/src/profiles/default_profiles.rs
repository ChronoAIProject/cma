//! Deterministic deployment-owned profiles created on a fresh database.

use async_trait::async_trait;
use cma_types::{
    AgentProfileId, SandboxProfileId, ServiceId, StoreError, SubjectId, WorkspaceProfileId,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use serde::de::DeserializeOwned;

use crate::platform::{
    DEFAULT_AGENT_PROFILE_ID, DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID,
};

use super::default_metadata::{
    default_publication_matches, default_revision_matches, published_profile, SEEDED_AT,
};
use super::document_encoding::{revision_document, revision_key};
use super::{
    AgentProfile, AgentProfileContent, AgentProfileRef, AgentProfileRevision, AgentProvider,
    ModelAccess, PermissionLevel, ProfileCapacityBounds, ProfileError, ProfileStoreError,
    ProfileVisibility, PublicValueScanner, SandboxProfile, SandboxProfileContent,
    SandboxProfileRevision, ThinkingEffort, WorkspaceLocation, WorkspaceProfile,
    WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileRevision,
};

pub const SYSTEM_OWNER: &str = "system";
const DEFAULT_MAX_WORKSPACES: u8 = 4;
const DEFAULT_MAX_AGENTS_PER_WORKSPACE: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultProfileSpec {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub agent_model: String,
    pub agent_effort: ThinkingEffort,
}

pub struct DefaultProfileRecords {
    pub agent: AgentProfile,
    pub agent_revision: AgentProfileRevision,
    pub workspace: WorkspaceProfile,
    pub workspace_revision: WorkspaceProfileRevision,
    pub sandbox: SandboxProfile,
    pub sandbox_revision: SandboxProfileRevision,
}

impl DefaultProfileSpec {
    /// Build the deployment-owned records in dependency order.
    // Open proof — Bind each default field and child revision to the supplied deployment configuration.
    pub async fn records(
        &self,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
        baseline_services: &[&str],
    ) -> Result<DefaultProfileRecords, StoreError> {
        let owner = SubjectId::new(SYSTEM_OWNER);
        let agent = AgentProfile {
            internal: false,
            id: AgentProfileId(DEFAULT_AGENT_PROFILE_ID.into()),
            owner: owner.clone(),
            name: "Default agent".into(),
            description: "Deployment-owned default agent profile.".into(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: AgentProfileContent {
                isolated_agent: false,
                model: Some(self.agent_model.clone()),
                thinking_effort: self.agent_effort,
                permission_level: PermissionLevel::Autonomous,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
            draft_version: 1,
            created_at: SEEDED_AT.into(),
            updated_at: SEEDED_AT.into(),
            retired_at: None,
        };
        let agent_revision = agent
            .publish(DEFAULT_PROFILE_REVISION, SEEDED_AT.into())
            .map_err(profile_invalid)?;
        let workspace = WorkspaceProfile {
            internal: false,
            id: WorkspaceProfileId(DEFAULT_WORKSPACE_PROFILE_ID.into()),
            owner: owner.clone(),
            name: "Default workspace".into(),
            description: "Deployment-owned default workspace profile.".into(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "workspace".into(),
                },
                name: "workspace".into(),
                setup_commands: Vec::new(),
                agent_profiles: vec![AgentProfileRef::new(
                    agent.id.clone(),
                    DEFAULT_PROFILE_REVISION,
                )],
            },
            draft_version: 1,
            created_at: SEEDED_AT.into(),
            updated_at: SEEDED_AT.into(),
            retired_at: None,
        };
        let workspace_revision = workspace
            .publish(DEFAULT_PROFILE_REVISION, SEEDED_AT.into())
            .map_err(profile_invalid)?;
        let sandbox = SandboxProfile {
            internal: false,
            availability: Default::default(),
            id: SandboxProfileId(DEFAULT_SANDBOX_PROFILE_ID.into()),
            owner,
            name: "Default sandbox".into(),
            description: "Deployment-owned default sandbox profile.".into(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: self.cpu_millis,
                memory_mib: self.memory_mib,
                service_scopes: baseline_services
                    .iter()
                    .map(|id| ServiceId::new(*id))
                    .collect(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: DEFAULT_MAX_WORKSPACES,
                max_agents_per_workspace: DEFAULT_MAX_AGENTS_PER_WORKSPACE,
                workspace_profiles: vec![WorkspaceProfileRef::new(
                    workspace.id.clone(),
                    DEFAULT_PROFILE_REVISION,
                )],
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
            draft_version: 1,
            created_at: SEEDED_AT.into(),
            updated_at: SEEDED_AT.into(),
            retired_at: None,
        };
        let sandbox_revision = sandbox
            .publish(DEFAULT_PROFILE_REVISION, SEEDED_AT.into(), bounds, scanner)
            .await
            .map_err(profile_invalid)?;
        Ok(DefaultProfileRecords {
            agent,
            agent_revision,
            workspace,
            workspace_revision,
            sandbox,
            sandbox_revision,
        })
    }
}

/// Bootstrap effects supplied by the application that owns the Mongo schema.
#[async_trait]
pub trait DefaultProfileBackend: Sync {
    async fn insert_seed(
        &self,
        collection: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<()>;
    async fn find_seed(
        &self,
        collection: &Collection<Document>,
        filter: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        collection.find_one(filter).await
    }

    fn require_version(&self, document: &Document) -> Result<(), String>;
    fn read_record<T: DeserializeOwned>(&self, document: &Document) -> Result<T, String>;
    fn log_held_document(&self, collection: &str, id: Option<&Bson>);
    fn replace_held_profiles(&self, held: Vec<String>);
}

/// Collections and typed codecs for one kind of deployment-owned profile.
pub struct DefaultProfileKind<'a, Profile, Revision> {
    pub profiles: &'a Collection<Document>,
    pub revisions: &'a Collection<Document>,
    pub encode_profile: fn(&Profile) -> Result<Document, ProfileStoreError>,
    pub read_profile: fn(&Document) -> Result<Profile, ProfileStoreError>,
    pub read_revision: fn(&Document) -> Result<Revision, ProfileStoreError>,
}

pub struct DefaultProfileBootstrap<'a, B> {
    pub backend: &'a B,
    pub agent: DefaultProfileKind<'a, AgentProfile, AgentProfileRevision>,
    pub workspace: DefaultProfileKind<'a, WorkspaceProfile, WorkspaceProfileRevision>,
    pub sandbox: DefaultProfileKind<'a, SandboxProfile, SandboxProfileRevision>,
    pub schema_version: i64,
    pub baseline_services: &'a [&'a str],
    pub contain_documents: bool,
}

impl<B: DefaultProfileBackend> DefaultProfileBootstrap<'_, B> {
    // Open proof — Preserve the per-kind aggregate and revision write plan before verification.
    pub async fn seed_default_profiles(
        &self,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), StoreError> {
        let records = spec
            .records(bounds, scanner, self.baseline_services)
            .await?;
        let documents = [
            (
                self.agent.profiles,
                published_profile(
                    (self.agent.encode_profile)(&records.agent).map_err(profile_store_error)?,
                ),
            ),
            (
                self.agent.revisions,
                revision_document(
                    records.agent.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.agent_revision,
                    self.schema_version,
                )
                .map_err(profile_store_error)?,
            ),
            (
                self.workspace.profiles,
                published_profile(
                    (self.workspace.encode_profile)(&records.workspace)
                        .map_err(profile_store_error)?,
                ),
            ),
            (
                self.workspace.revisions,
                revision_document(
                    records.workspace.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.workspace_revision,
                    self.schema_version,
                )
                .map_err(profile_store_error)?,
            ),
            (
                self.sandbox.profiles,
                published_profile(
                    (self.sandbox.encode_profile)(&records.sandbox).map_err(profile_store_error)?,
                ),
            ),
            (
                self.sandbox.revisions,
                revision_document(
                    records.sandbox.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.sandbox_revision,
                    self.schema_version,
                )
                .map_err(profile_store_error)?,
            ),
        ];
        for (collection, document) in documents {
            insert_if_absent(self.backend, collection, &document).await?;
        }
        if self.verify_default_profiles(&records).await? {
            tracing::info!("deployment-owned default profiles are ready");
        }
        Ok(())
    }

    // Open proof — Preserve verification and containment ordering after record construction.
    pub async fn verify_seeded_profiles(
        &self,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), StoreError> {
        let records = spec
            .records(bounds, scanner, self.baseline_services)
            .await?;
        self.verify_default_profiles(&records).await?;
        Ok(())
    }

    // Open proof — Preserve each pair's health and the ordered contained profile IDs.
    async fn verify_default_profiles(
        &self,
        expected: &DefaultProfileRecords,
    ) -> Result<bool, StoreError> {
        let agent = verify_profile(
            self.agent.profiles,
            expected.agent.id.as_str(),
            &expected.agent,
            self.agent.read_profile,
            |profile| &mut profile.uses_count,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let agent_revision = verify_revision(
            self.agent.revisions,
            expected.agent.id.as_str(),
            &expected.agent_revision,
            self.agent.read_revision,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let workspace = verify_profile(
            self.workspace.profiles,
            expected.workspace.id.as_str(),
            &expected.workspace,
            self.workspace.read_profile,
            |profile| &mut profile.uses_count,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let workspace_revision = verify_revision(
            self.workspace.revisions,
            expected.workspace.id.as_str(),
            &expected.workspace_revision,
            self.workspace.read_revision,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let sandbox = verify_profile(
            self.sandbox.profiles,
            expected.sandbox.id.as_str(),
            &expected.sandbox,
            self.sandbox.read_profile,
            |profile| &mut profile.uses_count,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let sandbox_revision = verify_revision(
            self.sandbox.revisions,
            expected.sandbox.id.as_str(),
            &expected.sandbox_revision,
            self.sandbox.read_revision,
            self.contain_documents,
            self.backend,
        )
        .await?;
        let held: Vec<_> = [
            (expected.agent.id.as_str(), agent && agent_revision),
            (
                expected.workspace.id.as_str(),
                workspace && workspace_revision,
            ),
            (expected.sandbox.id.as_str(), sandbox && sandbox_revision),
        ]
        .into_iter()
        .filter(|(_, healthy)| !healthy)
        .map(|(id, _)| id.to_string())
        .collect();
        let healthy = held.is_empty();
        if self.contain_documents {
            self.backend.replace_held_profiles(held);
        }
        Ok(healthy)
    }
}

fn profile_invalid(error: ProfileError) -> StoreError {
    StoreError::Malformed(format!("default profile configuration is invalid: {error}"))
}

fn profile_store_error(error: ProfileStoreError) -> StoreError {
    match error {
        ProfileStoreError::Unavailable(message) => StoreError::Unavailable(message),
        error => StoreError::Malformed(error.to_string()),
    }
}

async fn insert_if_absent(
    backend: &impl DefaultProfileBackend,
    collection: &Collection<Document>,
    document: &Document,
) -> Result<(), StoreError> {
    let id = document
        .get("_id")
        .cloned()
        .ok_or_else(|| StoreError::Malformed("default profile document has no id".into()))?;
    backend
        .insert_seed(
            collection,
            doc! { "_id": id },
            doc! { "$setOnInsert": document },
        )
        .await
        .map_err(|error| {
            StoreError::Unavailable(format!(
                "seed {} default profile document: {error}",
                collection.name()
            ))
        })
}

async fn verify_profile<T: PartialEq + DeserializeOwned>(
    collection: &Collection<Document>,
    id: &str,
    expected: &T,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    usage: fn(&mut T) -> &mut u64,
    contain_documents: bool,
    backend: &impl DefaultProfileBackend,
) -> Result<bool, StoreError> {
    let document = required_document(backend, collection, id).await?;
    if !default_publication_matches(&document) {
        if contain_documents {
            return hold_default_metadata(backend, collection, &document, |record| {
                default_profile_matches(record, expected, usage)
            });
        }
        return Err(StoreError::Malformed(format!(
            "deployment default {id} disagrees with this process configuration"
        )));
    }
    let Some(actual) = decode_default(backend, collection, id, &document, decode)? else {
        return Ok(false);
    };
    if default_profile_matches(actual, expected, usage) {
        return Ok(true);
    }
    Err(StoreError::Malformed(format!(
        "deployment default {id} disagrees with this process configuration"
    )))
}

/// Compare deployment configuration while allowing the current usage counter.
pub fn default_profile_matches<T: PartialEq>(
    mut actual: T,
    expected: &T,
    usage: fn(&mut T) -> &mut u64,
) -> bool {
    // Usage is derived activity, not deployment configuration. Never write it back.
    *usage(&mut actual) = 0;
    &actual == expected
}

async fn verify_revision<T: PartialEq + DeserializeOwned>(
    collection: &Collection<Document>,
    profile_id: &str,
    expected: &T,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    contain_documents: bool,
    backend: &impl DefaultProfileBackend,
) -> Result<bool, StoreError> {
    let id = revision_key(profile_id, DEFAULT_PROFILE_REVISION);
    let document = required_document(backend, collection, &id).await?;
    if !default_revision_matches(&document, profile_id) {
        if contain_documents {
            return hold_default_metadata(backend, collection, &document, |record: T| {
                &record == expected
            });
        }
        return Err(StoreError::Malformed(format!(
            "deployment default revision {id} disagrees with this process configuration"
        )));
    }
    let Some(actual) = decode_default(backend, collection, &id, &document, decode)? else {
        return Ok(false);
    };
    if &actual == expected {
        return Ok(true);
    }
    Err(StoreError::Malformed(format!(
        "deployment default revision {id} disagrees with this process configuration"
    )))
}

fn hold_default_metadata<T: DeserializeOwned>(
    backend: &impl DefaultProfileBackend,
    collection: &Collection<Document>,
    document: &Document,
    matches: impl FnOnce(T) -> bool,
) -> Result<bool, StoreError> {
    backend
        .require_version(document)
        .map_err(StoreError::Malformed)?;
    if document.contains_key("account_erasure_retained")
        || backend
            .read_record::<T>(document)
            .is_ok_and(|record| !matches(record))
    {
        return Err(StoreError::Malformed(
            "deployment default payload conflicts with process configuration".into(),
        ));
    }
    backend.log_held_document(collection.name(), document.get("_id"));
    Ok(false)
}

fn decode_default<T: DeserializeOwned>(
    backend: &impl DefaultProfileBackend,
    collection: &Collection<Document>,
    id: &str,
    document: &Document,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, StoreError> {
    backend
        .require_version(document)
        .map_err(StoreError::Malformed)?;
    match decode(document) {
        Ok(record) => Ok(Some(record)),
        Err(ProfileStoreError::Corrupt(_))
            if !document.contains_key("account_erasure_retained")
                && backend.read_record::<T>(document).is_err() =>
        {
            tracing::error!(
                collection = collection.name(),
                document_id = id,
                failure = "malformed_profile_payload",
                "Deployment default Profile quarantined in place"
            );
            Ok(None)
        }
        Err(error) => Err(profile_store_error(error)),
    }
}

async fn required_document(
    backend: &impl DefaultProfileBackend,
    collection: &Collection<Document>,
    id: &str,
) -> Result<Document, StoreError> {
    backend
        .find_seed(collection, doc! { "_id": id })
        .await
        .map_err(|error| StoreError::Unavailable(error.to_string()))?
        .ok_or_else(|| StoreError::Malformed(format!("default profile document {id} is missing")))
}
