//! Deterministic deployment-owned Profile sets and startup verification.

use layer2_core::profiles::{
    AgentProfile, AgentProfileContent, AgentProfileRevision, AgentProvider, ModelAccess,
    PermissionLevel, ProfileCapacityBounds, ProfileStoreError, ProfileVisibility, SandboxProfile,
    SandboxProfileContent, SandboxProfileRevision, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfile, WorkspaceProfileContent, WorkspaceProfileRevision,
};
use layer2_core::{PlatformDefaults, StoreError, SubjectId, DEFAULT_PROFILE_REVISION};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use super::profile_documents::revision_document;
use super::sandbox_mongo::MongoProfileStore;
use super::{agent_profiles, sandbox_profiles, workspace_profiles};

pub(super) const SYSTEM_OWNER: &str = "system";
const SEEDED_AT: &str = "2026-09-05T00:00:00Z";
const DEFAULT_MAX_WORKSPACES: u8 = 4;
const DEFAULT_MAX_AGENTS_PER_WORKSPACE: u8 = 4;

mod verification;
mod version;
use verification::{verify_profile, verify_revision};
pub(super) use version::DefaultProfileVersion;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DefaultProfileSpec {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub agent_model: String,
    pub agent_effort: ThinkingEffort,
}

struct DefaultProfileRecords {
    agent: AgentProfile,
    agent_revision: AgentProfileRevision,
    workspace: WorkspaceProfile,
    workspace_revision: WorkspaceProfileRevision,
    sandbox: SandboxProfile,
    sandbox_revision: SandboxProfileRevision,
}

impl DefaultProfileSpec {
    async fn records(
        &self,
        version: DefaultProfileVersion,
        bounds: ProfileCapacityBounds,
        scanner: &dyn layer2_core::profiles::PublicValueScanner,
    ) -> Result<DefaultProfileRecords, StoreError> {
        let owner = SubjectId::new(SYSTEM_OWNER);
        let defaults = version.defaults();
        let (model, effort) = match version {
            DefaultProfileVersion::V2 => (self.agent_model.as_str(), self.agent_effort),
            DefaultProfileVersion::V3 => ("gpt-6.2-sol", ThinkingEffort::High),
        };
        let agent = AgentProfile {
            internal: false,
            id: defaults.agent_profile.id.clone(),
            owner: owner.clone(),
            name: "Default agent".into(),
            description: "Deployment-owned default agent profile.".into(),
            visibility: ProfileVisibility::Public,
            forked_from: None,
            uses_count: 0,
            draft: AgentProfileContent {
                isolated_agent: false,
                model: Some(model.into()),
                thinking_effort: effort,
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
            id: defaults.workspace_profile.id.clone(),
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
                agent_profiles: vec![defaults.agent_profile],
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
            id: defaults.sandbox_profile.id,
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
                nyxid_services: crate::config::REQUIRED_BASELINE_SERVICES
                    .iter()
                    .map(|id| layer2_core::ServiceId::new(*id))
                    .collect(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: DEFAULT_MAX_WORKSPACES,
                max_agents_per_workspace: DEFAULT_MAX_AGENTS_PER_WORKSPACE,
                workspace_profiles: vec![defaults.workspace_profile],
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

impl MongoProfileStore {
    pub(crate) async fn prepare_default_profiles(
        &self,
        defaults: &PlatformDefaults,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn layer2_core::profiles::PublicValueScanner,
    ) -> Result<(), StoreError> {
        if DefaultProfileVersion::selects_candidate(defaults)? {
            let candidate = spec
                .records(DefaultProfileVersion::V3, bounds, scanner)
                .await?;
            if !self.verify_default_profiles(&candidate).await? {
                return Err(StoreError::Malformed(
                    "active candidate default Profiles could not be verified".into(),
                ));
            }
        } else if DefaultProfileVersion::V2.referenced_by(defaults) {
            self.seed_default_profiles(spec, bounds, scanner).await?;
        }
        Ok(())
    }

    pub(super) async fn seed_default_profiles(
        &self,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn layer2_core::profiles::PublicValueScanner,
    ) -> Result<(), StoreError> {
        self.publish_default_profiles(DefaultProfileVersion::V2, spec, bounds, scanner)
            .await
    }

    pub(super) async fn publish_default_profiles(
        &self,
        version: DefaultProfileVersion,
        spec: &DefaultProfileSpec,
        bounds: ProfileCapacityBounds,
        scanner: &dyn layer2_core::profiles::PublicValueScanner,
    ) -> Result<(), StoreError> {
        let records = spec.records(version, bounds, scanner).await?;
        let documents = [
            (
                &self.agent_profiles,
                published_profile(
                    agent_profiles::document(&records.agent).map_err(profile_store_error)?,
                ),
            ),
            (
                &self.agent_revisions,
                revision_document(
                    records.agent.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.agent_revision,
                )
                .map_err(profile_store_error)?,
            ),
            (
                &self.workspace_profiles,
                published_profile(
                    workspace_profiles::document(&records.workspace)
                        .map_err(profile_store_error)?,
                ),
            ),
            (
                &self.workspace_revisions,
                revision_document(
                    records.workspace.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.workspace_revision,
                )
                .map_err(profile_store_error)?,
            ),
            (
                &self.sandbox_profiles,
                published_profile(
                    sandbox_profiles::document(&records.sandbox).map_err(profile_store_error)?,
                ),
            ),
            (
                &self.sandbox_revisions,
                revision_document(
                    records.sandbox.id.as_str(),
                    DEFAULT_PROFILE_REVISION,
                    &records.sandbox_revision,
                )
                .map_err(profile_store_error)?,
            ),
        ];
        for (collection, document) in documents {
            insert_if_absent(collection, &document).await?;
        }
        if self.verify_default_profiles(&records).await? {
            tracing::info!("deployment-owned default profiles are ready");
        } else if matches!(version, DefaultProfileVersion::V3) {
            return Err(StoreError::Malformed(
                "published candidate default Profiles could not be verified".into(),
            ));
        }
        Ok(())
    }

    async fn verify_default_profiles(
        &self,
        expected: &DefaultProfileRecords,
    ) -> Result<bool, StoreError> {
        let agent = verify_profile(
            &self.agent_profiles,
            expected.agent.id.as_str(),
            &expected.agent,
            agent_profiles::read_profile,
            |profile| &mut profile.uses_count,
            self.startup_document_containment,
        )
        .await?;
        let agent_revision = verify_revision(
            &self.agent_revisions,
            expected.agent.id.as_str(),
            &expected.agent_revision,
            agent_profiles::read_revision,
            self.startup_document_containment,
        )
        .await?;
        let workspace = verify_profile(
            &self.workspace_profiles,
            expected.workspace.id.as_str(),
            &expected.workspace,
            workspace_profiles::read_profile,
            |profile| &mut profile.uses_count,
            self.startup_document_containment,
        )
        .await?;
        let workspace_revision = verify_revision(
            &self.workspace_revisions,
            expected.workspace.id.as_str(),
            &expected.workspace_revision,
            workspace_profiles::read_revision,
            self.startup_document_containment,
        )
        .await?;
        let sandbox = verify_profile(
            &self.sandbox_profiles,
            expected.sandbox.id.as_str(),
            &expected.sandbox,
            sandbox_profiles::read_profile,
            |profile| &mut profile.uses_count,
            self.startup_document_containment,
        )
        .await?;
        let sandbox_revision = verify_revision(
            &self.sandbox_revisions,
            expected.sandbox.id.as_str(),
            &expected.sandbox_revision,
            sandbox_profiles::read_revision,
            self.startup_document_containment,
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
        if self.startup_document_containment {
            *self
                .held_default_profiles
                .write()
                .expect("default Profile holds") = held;
        }
        Ok(healthy)
    }
}

fn profile_invalid(error: layer2_core::profiles::ProfileError) -> StoreError {
    StoreError::Malformed(format!("default profile configuration is invalid: {error}"))
}

fn profile_store_error(error: ProfileStoreError) -> StoreError {
    match error {
        ProfileStoreError::Unavailable(message) => StoreError::Unavailable(message),
        error => StoreError::Malformed(error.to_string()),
    }
}

fn published_profile(mut document: Document) -> Document {
    document.insert("last_revision", i64::from(DEFAULT_PROFILE_REVISION));
    document.insert("latest_published_at", SEEDED_AT);
    document
}

async fn insert_if_absent(
    collection: &Collection<Document>,
    document: &Document,
) -> Result<(), StoreError> {
    let id = document
        .get("_id")
        .cloned()
        .ok_or_else(|| StoreError::Malformed("default profile document has no id".into()))?;
    collection
        .update_one(doc! { "_id": id }, doc! { "$setOnInsert": document })
        .upsert(true)
        .await
        .map(|_| ())
        .map_err(|error| {
            StoreError::Unavailable(format!(
                "seed {} default profile document: {error}",
                collection.name()
            ))
        })
}

#[cfg(test)]
#[path = "default_profiles_tests.rs"]
mod tests;
