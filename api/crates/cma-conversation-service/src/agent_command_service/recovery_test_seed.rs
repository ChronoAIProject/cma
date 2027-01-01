use std::sync::Arc;

use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, InMemorySandboxStore, SandboxStore, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::*;
use layer2_core::{
    AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId, SandboxProfileId,
    SubjectId, WorkspaceId, WorkspaceProfileId, WorktreeId,
};

const NOW: &str = "2026-09-05T00:00:00Z";

// formal: no decision — Fill the in-memory store with one ready Sandbox and its Agent for the recovery fixture.
pub(super) async fn ready_store() -> Arc<InMemorySandboxStore> {
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let store = Arc::new(InMemorySandboxStore::default());
    let mut parent = Sandbox {
        id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        name: "sandbox".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("profile-sandbox".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 16,
                max_agents_per_workspace: 16,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            boot_id: Some("a".repeat(32)),
            runtime_id: "runtime".into(),
            runtime_version: "v1".into(),
            provision_generation: Some(3),
            bound_at: NOW.into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![],
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 16,
            max_agents_per_workspace: 16,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    };
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 8,
            template_name: "fixture-home".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-volume".into(),
        storage_generation: "fixture-volume-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 3;
    store.create_sandbox(parent).await.unwrap();
    store
        .create_workspace(Workspace {
            id: WorkspaceId("workspace".into()),
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId::new("owner"),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("profile-workspace".into()),
                revision: 1,
                digest: "b".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "workspace".into(),
                    },
                    name: "workspace".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            },
            name: "workspace".into(),
            path: "/home/cma/workspace".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: Some("c".repeat(40)),
            status: WorkspaceStatus::Ready,
            work: WorkspaceWorkState::new(NOW.into()),
            next_worktree_number: 1,
            created_at: NOW.into(),
            ready_at: Some(NOW.into()),
            failed: None,
            removed_at: None,
            revision: 1,
        })
        .await
        .unwrap();
    store
        .create_worktree(Worktree {
            id: WorktreeId("worktree".into()),
            workspace_id: WorkspaceId("workspace".into()),
            sandbox_id: SandboxId("sandbox".into()),
            owner: SubjectId::new("owner"),
            name: "wt-worktree".into(),
            path: "/home/cma/workspace/.worktrees/worktree".into(),
            branch: "cma/worktree".into(),
            base_commit: "c".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(AgentId("agent".into())),
            revision: 1,
        })
        .await
        .unwrap();
    let agent = Agent {
        id: AgentId("agent".into()),
        worktree_id: WorktreeId("worktree".into()),
        workspace_id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId::new("owner"),
        creation_key: "manual:agent".into(),
        creation_fingerprint: "d".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("profile-agent".into()),
            revision: 1,
            digest: "e".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Usage,
            RuntimeCapability::Resources,
        ]),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("ordinary-conversation".into()),
            runtime_generation: Some(3),
            last_seq: 1,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    };
    store.create_agent(agent.clone()).await.unwrap();
    store
        .append_agent_log(
            &agent.id,
            NOW.into(),
            AgentLogKind::Created {
                workspace_id: agent.workspace_id,
                worktree_id: agent.worktree_id,
            },
        )
        .await
        .unwrap();
    store
}
