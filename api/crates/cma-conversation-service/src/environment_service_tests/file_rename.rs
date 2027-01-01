use super::{
    AgentStore, Arc, NOW, NoOrganizations, Probe, ResourceAccessService, RuntimeBinding,
    SandboxStore, WorkspaceStore, WorktreeStore, agent, context, persistent_home, sandbox, store,
    workspace, worktree,
};
use crate::file_rename;
use layer2_core::{
    resource_access::{AccessError, CallerContext, ResourceAccessError},
    sandbox::agent_filesystem::{AgentFileError, AgentFileService},
};

async fn fixture() -> (Arc<AgentFileService>, CallerContext) {
    let store = Arc::new(store::InMemorySandboxStore::default());
    let mut root = sandbox();
    root.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_id: "runtime-test".into(),
        runtime_version: "image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    root.lifecycle.home = Some(Box::new(persistent_home()));
    store.create_sandbox(root).await.unwrap();
    store.create_workspace(workspace()).await.unwrap();
    store.create_worktree(worktree()).await.unwrap();
    store.create_agent(agent()).await.unwrap();
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    (
        AgentFileService::new(access, Arc::new(Probe::default())),
        context("owner"),
    )
}

#[tokio::test]
async fn rename_checks_authority_then_validates_destination_before_source() {
    let id = agent().id;
    let stranger = context("stranger");
    let overlong = "é".repeat(128);
    let at_limit = format!("{}a", "é".repeat(127));
    let lexical = "../outside";

    for enabled in [false, true] {
        let (files, owner) = fixture().await;
        let files = files.with_file_rename(enabled);
        assert!(matches!(
            file_rename::rename(
                &files,
                &stranger.caller,
                Some(&stranger),
                None,
                &id,
                (lexical, &overlong),
            )
            .await,
            Err(AgentFileError::Access(ResourceAccessError::Access(
                AccessError::NotFound
            )))
        ));

        for (paths, enabled_error) in [
            ((lexical, overlong.as_str()), AgentFileError::NameTooLong),
            ((overlong.as_str(), lexical), AgentFileError::Invalid),
            ((overlong.as_str(), "new"), AgentFileError::NameTooLong),
            (("dir/old", "other/new"), AgentFileError::Invalid),
            // Valid siblings reach the fixture adapter's default rename refusal.
            (("old", at_limit.as_str()), AgentFileError::Unsupported),
        ] {
            let expected = if enabled {
                enabled_error
            } else {
                AgentFileError::RenameDisabled
            };
            let error = file_rename::rename(&files, &owner.caller, Some(&owner), None, &id, paths)
                .await
                .unwrap_err();
            assert_eq!(
                std::mem::discriminant(&error),
                std::mem::discriminant(&expected),
                "rename {paths:?} with enabled={enabled} returned {error:?}"
            );
        }
    }
}
