use super::*;
use layer2_core::profiles::{InMemoryProfileStore, SandboxProfileStore};
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState,
    SandboxStatus, SandboxWorkState, SandboxWorkStep,
};
use layer3_adapter::SandboxCapacity;

fn bounds() -> ProfileCapacityBounds {
    ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8000,
        min_memory_mib: 128,
        max_memory_mib: 16384,
    }
}

fn sandbox_from_profile(profile: layer2_core::profiles::SandboxProfileRevision) -> Sandbox {
    let sandbox = Sandbox {
        id: SandboxId("sbx_repo_origin".into()),
        owner: SubjectId("owner".into()),
        name: "repo-origin".into(),
        origin: SandboxOrigin::Lifecycle {
            operation_id: "op_repo".into(),
        },
        profile: layer2_core::profiles::SandboxProfileSnapshot {
            id: profile.profile_id,
            revision: profile.revision,
            digest: profile.digest,
            always_on: None,
            content: profile.content,
        },
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            reaches: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        limits: SandboxLimits {
            max_workspaces: 16,
            max_agents_per_workspace: 16,
        },
        lifecycle: Default::default(),
        work: SandboxWorkState::new(
            SandboxWorkStep::ProvisionRuntime,
            "2026-09-05T00:00:00Z".into(),
        ),
        revision: 1,
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: "2026-09-05T00:00:00Z".into(),
        last_activity_at: "2026-09-05T00:00:00Z".into(),
        retired_at: None,
        purge_after: None,
    };
    sandbox.validate().unwrap();
    sandbox
}

#[tokio::test]
async fn plain_repository_agent_profiles_do_not_pin_default_agent_runtime_image() {
    let store = Arc::new(InMemoryProfileStore::default());
    let profiles =
        PrivateProfileCreationService::new(store.clone(), bounds(), Arc::new([] as [String; 0]));
    let caller = Caller::new(SubjectId::new("owner"), Authorization::new([]));
    let default_agent_image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));

    for (key, behavior, repo) in [
        (
            "repo-choice",
            LifecycleBehavior::RepositoryChoice,
            json!({"url": "https://github.com/example/project"}),
        ),
        (
            "public-repo",
            LifecycleBehavior::PublicRepository,
            json!({"url": "https://github.com/example/project", "ref": "a".repeat(40)}),
        ),
        (
            "managed-repo",
            LifecycleBehavior::ManagedRepository,
            json!({
                "url": "https://github.com/example/private",
                "ref": "b".repeat(40),
                "connection_id": "conn-1"
            }),
        ),
        (
            "prompt-repo",
            LifecycleBehavior::PromptRepository,
            json!({"url": "https://github.com/example/project"}),
        ),
    ] {
        let request: AgentLifecycleCreateRequest = serde_json::from_value(json!({
            "name": "Repo Agent",
            "initial_message": "Inspect the repo",
            "repository": repo,
        }))
        .unwrap();
        let (_, _, sandbox_ref) = create_profiles(
            &profiles,
            &caller,
            &request,
            Some(default_agent_image.clone()),
            key,
            SandboxCapacity {
                cpu_millis: 2_000,
                memory_mib: 4_096,
            },
            SandboxLimits {
                max_workspaces: 16,
                max_agents_per_workspace: 16,
            },
            behavior,
            Default::default(),
            "op_repo",
        )
        .await
        .unwrap();
        let revision = store
            .sandbox_profile_revision(&sandbox_ref.id, sandbox_ref.revision)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            revision.content.runtime_image, None,
            "plain default-Agent repository profile ({key}) must stay managed_agent"
        );
        let sandbox = sandbox_from_profile(revision);
        assert_eq!(sandbox.managed_runtime_lane(), Some(ReleasedLane::Agent));
        assert!(sandbox.has_managed_runtime_image());
        assert!(!sandbox.has_managed_desktop_image());
    }
}

#[tokio::test]
async fn explicit_image_desktop_machine_and_canary_profiles_keep_their_pinned_image() {
    let store = Arc::new(InMemoryProfileStore::default());
    let profiles =
        PrivateProfileCreationService::new(store.clone(), bounds(), Arc::new([] as [String; 0]));
    let caller = Caller::new(SubjectId::new("owner"), Authorization::new([]));
    let image = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    let canary_prefix = format!("runtime-canary/{}", "a".repeat(32));
    let canary_key = format!("{canary_prefix}{}", ".".repeat(256 - canary_prefix.len()));
    assert!(crate::store::canary_key::operation_id(&canary_key).is_some());

    for (key, body) in [
        (
            "custom-repo".to_string(),
            json!({
                "name": "Custom Repo Agent",
                "image": {"id": "custom-image"},
                "repository": {"url": "https://github.com/example/project"}
            }),
        ),
        (
            "desktop-repo".to_string(),
            json!({
                "name": "Desktop Repo Agent",
                "desktop": true,
                "repository": {"url": "https://github.com/example/project"}
            }),
        ),
        (
            "machine-repo".to_string(),
            json!({
                "name": "Shared Desktop Agent",
                "machine_included": true,
                "desktop": true,
                "repository": {"url": "https://github.com/example/project"}
            }),
        ),
        (
            canary_key,
            json!({
                "name": "Canary Agent",
                "initial_message": "Canary probe"
            }),
        ),
    ] {
        let request: AgentLifecycleCreateRequest = serde_json::from_value(body).unwrap();
        let (_, _, sandbox_ref) = create_profiles(
            &profiles,
            &caller,
            &request,
            Some(image.clone()),
            &key,
            SandboxCapacity {
                cpu_millis: 2_000,
                memory_mib: 4_096,
            },
            SandboxLimits {
                max_workspaces: 16,
                max_agents_per_workspace: 16,
            },
            LifecycleBehavior::PromptRepository,
            Default::default(),
            "op_keep",
        )
        .await
        .unwrap();
        let revision = store
            .sandbox_profile_revision(&sandbox_ref.id, sandbox_ref.revision)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            revision.content.runtime_image.as_deref(),
            Some(image.as_str()),
            "key {key} must retain its pinned runtime image"
        );
    }
}

#[tokio::test]
async fn plain_repository_profile_replays_pre_upgrade_pinned_profile_without_conflict() {
    let store = Arc::new(InMemoryProfileStore::default());
    let profiles =
        PrivateProfileCreationService::new(store.clone(), bounds(), Arc::new([] as [String; 0]));
    let caller = Caller::new(SubjectId::new("owner"), Authorization::new([]));
    let image = format!("registry.example/runtime@sha256:{}", "d".repeat(64));
    let request: AgentLifecycleCreateRequest = serde_json::from_value(json!({
        "name": "In-flight Repo Agent",
        "initial_message": "Inspect the repo",
        "repository": {"url": "https://github.com/example/project", "ref": "a".repeat(40)}
    }))
    .unwrap();
    let capacity = SandboxCapacity {
        cpu_millis: 2_000,
        memory_mib: 4_096,
    };
    let limits = SandboxLimits {
        max_workspaces: 16,
        max_agents_per_workspace: 16,
    };
    let key = "inflight-public";
    let workspace_content = WorkspaceProfileContent {
        location: repository_location(&request, LifecycleBehavior::PublicRepository, "op_1")
            .unwrap(),
        name: "workspace".into(),
        setup_commands: vec![],
        agent_profiles: vec![],
    };
    let workspace_rev = profiles
        .create_workspace_for_owner(
            &caller.subject,
            &format!("agent-manager:{key}:workspace"),
            display_name(&request.name, " workspace"),
            "Inline Agent Manager workspace".into(),
            workspace_content,
        )
        .await
        .unwrap();
    let workspace_ref = WorkspaceProfileRef {
        id: WorkspaceProfileId(workspace_rev.profile_id.to_string()),
        revision: workspace_rev.revision,
    };
    let legacy_content = inline_sandbox_content(
        &request,
        Some(image.clone()),
        capacity,
        limits,
        LifecycleBehavior::PublicRepository,
        Some(workspace_ref),
    )
    .unwrap();
    let pre_upgrade = profiles
        .create_sandbox_configured_for_owner(
            &caller.subject,
            &format!("agent-manager:{key}:sandbox"),
            layer2_core::profiles::PrivateSandboxProfileInput {
                name: display_name(&request.name, " sandbox"),
                description: "Inline Agent Manager sandbox configuration".into(),
                content: legacy_content,
                availability: Default::default(),
            },
        )
        .await
        .unwrap();

    let (_, _, replayed) = create_profiles(
        &profiles,
        &caller,
        &request,
        Some(image.clone()),
        key,
        capacity,
        limits,
        LifecycleBehavior::PublicRepository,
        Default::default(),
        "op_1",
    )
    .await
    .unwrap();
    assert_eq!(replayed.id, pre_upgrade.profile_id);
    assert_eq!(replayed.revision, pre_upgrade.revision);
}
