use layer2_core::profiles::store::{InMemoryProfileStore, WorkspaceProfileStore as _};
use layer2_core::profiles::{
    content_digest, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef,
    WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::Sandbox;
use layer2_core::{WorkspaceProfileId, DEFAULT_PROFILE_REVISION, DEFAULT_WORKSPACE_PROFILE_ID};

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
