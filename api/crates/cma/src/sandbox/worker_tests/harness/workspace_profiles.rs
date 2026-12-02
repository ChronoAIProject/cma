use layer2_core::profiles::store::{InMemoryProfileStore, WorkspaceProfileStore as _};
use layer2_core::profiles::{
    content_digest, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef,
    WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::binding::{BindingAdmissionFence, BindingStore};
use layer2_core::sandbox::{
    InMemorySandboxStore, Sandbox, SandboxCredentialSource, SandboxStoreError,
};
use layer2_core::{
    DeterministicKeyTree, WorkspaceProfileId, DEFAULT_PROFILE_REVISION,
    DEFAULT_WORKSPACE_PROFILE_ID,
};

use crate::sandbox::worker::native_create::ColdWorkspaceSeed;

pub(in crate::sandbox) struct FixtureWorkspaceProfiles {
    default: WorkspaceProfileSnapshot,
    explicit: Vec<WorkspaceProfileSnapshot>,
}

impl FixtureWorkspaceProfiles {
    pub(super) async fn capture(
        store: &InMemoryProfileStore,
        references: &[WorkspaceProfileRef],
    ) -> Self {
        let mut explicit = Vec::with_capacity(references.len());
        for reference in references {
            let revision = store
                .workspace_profile_revision(&reference.id, reference.revision)
                .await
                .expect("read fixture workspace profile")
                .expect("fixture workspace profile is pinned");
            explicit.push(WorkspaceProfileSnapshot::from(&revision));
        }
        let content = WorkspaceProfileContent {
            location: WorkspaceLocation::Directory {
                name: "workspace".into(),
            },
            name: "workspace".into(),
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        };
        Self {
            default: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId(DEFAULT_WORKSPACE_PROFILE_ID.into()),
                revision: DEFAULT_PROFILE_REVISION,
                digest: content_digest(&content).expect("hash fixture workspace profile"),
                content,
            },
            explicit,
        }
    }

    pub(super) async fn bootstrap(
        &self,
        store: &InMemorySandboxStore,
        parent: &Sandbox,
        keys: &DeterministicKeyTree,
    ) -> Result<ColdWorkspaceSeed, SandboxStoreError> {
        let SandboxCredentialSource::Binding { binding_id, .. } = &parent.credential.source else {
            return Ok(ColdWorkspaceSeed {
                id: keys.bootstrap_workspace_id(0),
                profile: self.get(parent, 0).ok_or(SandboxStoreError::Conflict)?,
            });
        };
        // Binding admission retains this reservation with the parent and the
        // immutable environment. Read it again when a fresh worker resumes.
        let binding = store
            .binding(binding_id)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        BindingAdmissionFence::environment(&binding).require_sandbox(&binding, parent)?;
        let content = binding
            .profile
            .environment
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?
            .workspace
            .clone();
        let identity = content_digest(&(&binding.binding_id, &binding.owner, &content))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let digest = content_digest(&content)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(ColdWorkspaceSeed {
            id: binding.workspace_id,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId(format!("wkp_{identity}")),
                revision: 1,
                digest,
                content,
            },
        })
    }

    pub(in crate::sandbox) fn get(
        &self,
        parent: &Sandbox,
        index: usize,
    ) -> Option<WorkspaceProfileSnapshot> {
        let references = &parent.profile.content.workspace_profiles;
        if references.is_empty() && index == 0 {
            return Some(self.default.clone());
        }
        let reference = references.get(index)?;
        self.explicit
            .iter()
            .find(|profile| profile.id == reference.id && profile.revision == reference.revision)
            .cloned()
    }
}
