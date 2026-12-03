use super::*;
use layer2_core::profiles::WorkspaceProfileStore;

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) async fn create_with_empty_bootstrap_roster(
        &self,
    ) -> Sandbox {
        let mut sandbox = self.provider.harness.create().await;
        let database = self.database();
        let profiles = MongoProfileStore::open(database.client(), database.name())
            .await
            .unwrap();
        let id = WorkspaceProfileId::generate();
        let at = layer2_core::now_rfc3339();
        profiles
            .create_workspace_profile(WorkspaceProfile {
                internal: false,
                id: id.clone(),
                owner: sandbox.owner.clone(),
                name: "Pause replay bootstrap".into(),
                description: "Bootstrap workspace for the Pause and Revive fixture.".into(),
                visibility: ProfileVisibility::Private,
                forked_from: None,
                uses_count: 0,
                draft: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "workspace".into(),
                    },
                    name: "workspace".into(),
                    setup_commands: Vec::new(),
                    agent_profiles: Vec::new(),
                },
                draft_version: 1,
                created_at: at.clone(),
                updated_at: at.clone(),
                retired_at: None,
            })
            .await
            .unwrap();
        let revision = profiles
            .publish_workspace_profile(&id, 1, at)
            .await
            .unwrap();
        sandbox.profile.content.workspace_profiles =
            vec![WorkspaceProfileRef::new(id, revision.revision)];
        sandbox.profile.digest =
            layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
        self.admit_create(sandbox).await
    }
}
