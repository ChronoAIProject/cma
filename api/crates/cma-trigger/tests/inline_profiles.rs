use std::sync::Arc;

use cma_trigger::inline_profiles::create_inline_trigger_profiles;
use cma_types::SubjectId;
use layer2_core::{
    profiles::{
        private_agent_profile_id, private_sandbox_profile_id, private_workspace_profile_id,
        AgentProfileStore, InMemoryProfileStore, PrivateProfileCreationService,
        ProfileCapacityBounds, ProfileVisibility, SandboxProfileStore, WorkspaceLocation,
        WorkspaceProfileStore,
    },
    trigger_domain::{TriggerInlineTarget, TriggerReferenceError},
};
use serde_json::json;

fn fixture() -> (
    Arc<InMemoryProfileStore>,
    Arc<PrivateProfileCreationService>,
) {
    let store = Arc::new(InMemoryProfileStore::default());
    let profiles = PrivateProfileCreationService::new(
        store.clone(),
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8_000,
            min_memory_mib: 128,
            max_memory_mib: 16_384,
        },
        Arc::new([] as [String; 0]),
    );
    (store, profiles)
}

fn target() -> TriggerInlineTarget {
    serde_json::from_value(json!({
        "agent": {
            "model": "gpt-5-codex",
            "reasoning_effort": "high",
            "permission_mode": "guarded",
            "services": ["api-github"],
        },
        "workspace": {
            "repository": {
                "url": "https://github.com/example/project",
                "reference": "release/main",
            }
        },
    }))
    .unwrap()
}

#[tokio::test]
async fn inline_profiles_preserve_linked_private_revisions_and_workspace_location() {
    let (store, profiles) = fixture();
    let owner = SubjectId::new("trigger-owner");
    let requested = target();
    let first = create_inline_trigger_profiles(
        &profiles,
        &owner,
        requested.clone(),
        "repository",
        1_000,
        1_024,
    )
    .await
    .unwrap();
    let repeated = create_inline_trigger_profiles(
        &profiles,
        &owner,
        requested.clone(),
        "repository",
        1_000,
        1_024,
    )
    .await
    .unwrap();
    assert_eq!(first, repeated);
    assert_eq!(first.inline, Some(requested));
    assert_eq!(
        first.agent_profile.id,
        private_agent_profile_id(&owner, "trigger-inline:repository:agent").unwrap()
    );
    assert_eq!(
        first.workspace_profile.id,
        private_workspace_profile_id(&owner, "trigger-inline:repository:workspace").unwrap()
    );
    assert_eq!(
        first.sandbox_profile.id,
        private_sandbox_profile_id(&owner, "trigger-inline:repository:sandbox").unwrap()
    );
    let agent = store
        .agent_profile(&first.agent_profile.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.owner, owner);
    assert!(agent.internal);
    assert_eq!(agent.visibility, ProfileVisibility::Private);
    assert_eq!(agent.draft.model.as_deref(), Some("gpt-5-codex"));

    let workspace = store
        .workspace_profile(&first.workspace_profile.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.owner, owner);
    assert!(workspace.internal);
    assert_eq!(workspace.visibility, ProfileVisibility::Private);
    assert_eq!(workspace.draft.agent_profiles, vec![first.agent_profile]);
    assert_eq!(
        workspace.draft.location,
        WorkspaceLocation::GitRepository {
            url: "https://github.com/example/project".into(),
            reference: Some("release/main".into()),
        }
    );
    let sandbox = store
        .sandbox_profile(&first.sandbox_profile.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox.owner, owner);
    assert!(sandbox.internal);
    assert_eq!(sandbox.visibility, ProfileVisibility::Private);
    assert_eq!(
        sandbox.draft.workspace_profiles,
        vec![first.workspace_profile]
    );
    assert_eq!(
        (sandbox.draft.cpu_millis, sandbox.draft.memory_mib),
        (1_000, 1_024)
    );
    assert_eq!(sandbox.draft.service_scopes[0].as_str(), "api-github");

    let mut default_reference = target();
    default_reference
        .workspace
        .as_mut()
        .unwrap()
        .repository
        .as_mut()
        .unwrap()
        .reference = None;
    let default_reference = create_inline_trigger_profiles(
        &profiles,
        &owner,
        default_reference,
        "default-reference",
        1_000,
        1_024,
    )
    .await
    .unwrap();
    let workspace = store
        .workspace_profile(&default_reference.workspace_profile.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        workspace.draft.location,
        WorkspaceLocation::GitRepository {
            url: "https://github.com/example/project".into(),
            reference: None,
        }
    );

    let mut directory = target();
    directory.workspace = None;
    let created =
        create_inline_trigger_profiles(&profiles, &owner, directory, "directory", 1_000, 1_024)
            .await
            .unwrap();
    let workspace = store
        .workspace_profile(&created.workspace_profile.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        workspace.draft.location,
        WorkspaceLocation::Directory {
            name: "workspace".into()
        }
    );
}

#[tokio::test]
async fn inline_profile_creation_stops_at_the_refused_workspace() {
    let (store, profiles) = fixture();
    let owner = SubjectId::new("trigger-owner");
    let mut requested = target();
    requested
        .workspace
        .as_mut()
        .unwrap()
        .repository
        .as_mut()
        .unwrap()
        .reference = Some("invalid ref".into());
    assert_eq!(
        create_inline_trigger_profiles(&profiles, &owner, requested, "refused", 1_000, 1_024).await,
        Err(TriggerReferenceError::Unavailable {
            field: "target.inline.workspace"
        }),
    );

    let agent = private_agent_profile_id(&owner, "trigger-inline:refused:agent").unwrap();
    let workspace =
        private_workspace_profile_id(&owner, "trigger-inline:refused:workspace").unwrap();
    let sandbox = private_sandbox_profile_id(&owner, "trigger-inline:refused:sandbox").unwrap();
    assert!(store
        .agent_profile_revision(&agent, 1)
        .await
        .unwrap()
        .is_some());
    assert!(store.workspace_profile(&workspace).await.unwrap().is_none());
    assert!(store.sandbox_profile(&sandbox).await.unwrap().is_none());
}
