use std::sync::{Arc, Mutex};

use crate::profiles::store::{
    InMemoryProfileStore, ProfilePage, ProfilePageRequest, ProfileStoreError, ProfileUseRecorder,
    WorkspaceProfileStore,
};
use crate::profiles::{
    content_digest, AgentProvider, MarketplaceLocator, ModelAccess, ProfileVisibility,
    SandboxProfileContent, SandboxProfileSnapshot, WorkspaceLocation, WorkspaceProfile,
    WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileRevision,
};
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::store::{SandboxEventStore, SandboxStore, WorkspaceStore};
use crate::{
    Authorization, Caller, Capability, SandboxId, SandboxProfileId, SubjectId, WorkspaceProfileId,
};

use super::*;

const NOW: &str = "2026-09-05T00:00:00Z";

#[path = "workspace_lifecycle_tests.rs"]
mod lifecycle;
#[path = "workspace_prepare_recovery_tests.rs"]
mod prepare_recovery;

#[derive(Clone, Copy, Debug)]
enum ProfileCorruption {
    AggregateId,
    RevisionProfileId,
    RevisionNumber,
    RevisionDigest,
    RevisionContent,
}

struct CorruptingWorkspaceProfiles {
    inner: Arc<InMemoryProfileStore>,
    corruption: ProfileCorruption,
}

#[async_trait::async_trait]
impl WorkspaceProfileStore for CorruptingWorkspaceProfiles {
    async fn create_workspace_profile(
        &self,
        profile: WorkspaceProfile,
    ) -> Result<(), ProfileStoreError> {
        self.inner.create_workspace_profile(profile).await
    }

    async fn workspace_profile(
        &self,
        id: &WorkspaceProfileId,
    ) -> Result<Option<WorkspaceProfile>, ProfileStoreError> {
        let mut profile = self.inner.workspace_profile(id).await?;
        if matches!(self.corruption, ProfileCorruption::AggregateId) {
            if let Some(profile) = &mut profile {
                profile.id = WorkspaceProfileId("wkp_wrong_aggregate".into());
            }
        }
        Ok(profile)
    }

    async fn save_workspace_draft(
        &self,
        expected_draft_version: u64,
        profile: WorkspaceProfile,
    ) -> Result<(), ProfileStoreError> {
        self.inner
            .save_workspace_draft(expected_draft_version, profile)
            .await
    }

    async fn publish_workspace_profile(
        &self,
        id: &WorkspaceProfileId,
        expected_draft_version: u64,
        published_at: String,
    ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
        self.inner
            .publish_workspace_profile(id, expected_draft_version, published_at)
            .await
    }

    async fn workspace_profile_revision(
        &self,
        id: &WorkspaceProfileId,
        revision: u32,
    ) -> Result<Option<WorkspaceProfileRevision>, ProfileStoreError> {
        let mut stored = self.inner.workspace_profile_revision(id, revision).await?;
        if let Some(stored) = &mut stored {
            match self.corruption {
                ProfileCorruption::AggregateId => {}
                ProfileCorruption::RevisionProfileId => {
                    stored.profile_id = WorkspaceProfileId("wkp_wrong_revision".into());
                }
                ProfileCorruption::RevisionNumber => stored.revision += 1,
                ProfileCorruption::RevisionDigest => stored.digest = "wrong-digest".into(),
                ProfileCorruption::RevisionContent => {
                    stored.content.location = WorkspaceLocation::Directory {
                        name: "../invalid".into(),
                    };
                    stored.content.name = "../invalid".into();
                    stored.digest = content_digest(&stored.content).unwrap();
                }
            }
        }
        Ok(stored)
    }

    async fn list_workspace_profile_revisions(
        &self,
        id: &WorkspaceProfileId,
        page: &ProfilePageRequest,
    ) -> Result<ProfilePage<WorkspaceProfileRevision>, ProfileStoreError> {
        self.inner.list_workspace_profile_revisions(id, page).await
    }

    async fn list_workspace_profiles(
        &self,
        owner: Option<&SubjectId>,
        public_only: bool,
        page: &ProfilePageRequest,
    ) -> Result<ProfilePage<WorkspaceProfile>, ProfileStoreError> {
        self.inner
            .list_workspace_profiles(owner, public_only, page)
            .await
    }

    async fn retire_workspace_profile(
        &self,
        id: &WorkspaceProfileId,
        owner: &SubjectId,
        retired_at: String,
    ) -> Result<(), ProfileStoreError> {
        self.inner
            .retire_workspace_profile(id, owner, retired_at)
            .await
    }
}

struct RecordingUseRecorder {
    calls: Mutex<Vec<MarketplaceLocator>>,
    fail: bool,
}

impl RecordingUseRecorder {
    fn failing() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail: true,
        }
    }

    fn calls(&self) -> Vec<MarketplaceLocator> {
        self.calls.lock().expect("recorder lock").clone()
    }
}

#[async_trait::async_trait]
impl ProfileUseRecorder for RecordingUseRecorder {
    async fn record_profile_use(
        &self,
        locator: &MarketplaceLocator,
    ) -> Result<(), ProfileStoreError> {
        self.calls
            .lock()
            .expect("recorder lock")
            .push(locator.clone());
        if self.fail {
            Err(ProfileStoreError::Unavailable(
                "test recorder failure".into(),
            ))
        } else {
            Ok(())
        }
    }
}

fn caller(subject: &str) -> Caller {
    Caller::new(
        SubjectId(subject.into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn launch_caller(subject: &str, authority: Capability) -> Caller {
    Caller::new(SubjectId(subject.into()), Authorization::new([authority]))
}

fn profile(
    id: &str,
    owner: &str,
    name: &str,
    visibility: ProfileVisibility,
    setup_commands: Vec<String>,
) -> WorkspaceProfile {
    WorkspaceProfile {
        internal: false,
        id: WorkspaceProfileId(id.into()),
        owner: SubjectId(owner.into()),
        name: format!("{name} profile"),
        description: "Workspace service test profile".into(),
        visibility,
        forked_from: None,
        uses_count: 0,
        draft: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory { name: name.into() },
            name: name.into(),
            setup_commands,
            agent_profiles: Vec::new(),
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    }
}

async fn publish(
    profiles: &InMemoryProfileStore,
    profile: WorkspaceProfile,
) -> WorkspaceProfileRef {
    let id = profile.id.clone();
    profiles.create_workspace_profile(profile).await.unwrap();
    let revision = profiles
        .publish_workspace_profile(&id, 1, NOW.into())
        .await
        .unwrap();
    WorkspaceProfileRef::new(id, revision.revision)
}

async fn digest(profiles: &InMemoryProfileStore, reference: &WorkspaceProfileRef) -> String {
    profiles
        .workspace_profile_revision(&reference.id, reference.revision)
        .await
        .unwrap()
        .unwrap()
        .digest
}

async fn use_count(profiles: &InMemoryProfileStore, id: &WorkspaceProfileId) -> u64 {
    profiles
        .workspace_profile(id)
        .await
        .unwrap()
        .unwrap()
        .uses_count
}

fn sandbox(
    id: &str,
    status: SandboxStatus,
    workspace_profiles: Vec<WorkspaceProfileRef>,
    max_workspaces: u8,
) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId("consumer".into()),
        name: id.into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_workspace_service".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: Vec::new(),
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces,
                max_agents_per_workspace: 4,
                workspace_profiles,
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: Vec::new(),
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

fn request(profile: WorkspaceProfileRef, confirmed_digest: Option<String>) -> CreateWorkspace {
    CreateWorkspace {
        profile,
        confirmed_digest,
    }
}

#[path = "workspace_service_tests/catalogue.rs"]
mod catalogue;
#[path = "workspace_service_tests/profile_provisioning.rs"]
mod profile_provisioning;
