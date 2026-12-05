#[path = "agent_reads_tests/command_admission_tests.rs"]
mod command_admission_tests;
#[path = "agent_reads_tests/conversation_gap_tests.rs"]
mod conversation_gap_tests;
#[path = "agent_reads_tests/message_feedback_tests.rs"]
mod message_feedback_tests;
#[path = "agent_reads_tests/opening_projection_tests.rs"]
mod opening_projection_tests;
#[path = "agent_reads_tests/pagination.rs"]
mod pagination;
#[path = "agent_reads_tests/read_access.rs"]
mod read_access;
#[path = "agent_reads_tests/resource_access_tests.rs"]
mod resource_access_tests;
#[path = "agent_reads_tests/transcript_queue.rs"]
mod transcript_queue;
#[path = "agent_reads_tests/transcript_steering.rs"]
mod transcript_steering;
#[path = "agent_reads_tests/unpublished_identity_tests.rs"]
mod unpublished_identity_tests;
#[path = "agent_reads_tests/usage_and_log_validation.rs"]
mod usage_and_log_validation;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use crate::{
    AgentId, AgentProfileId, Authorization, Caller, Capability, RuntimeCapabilities,
    RuntimeCapability, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorkspaceProfileId,
    WorktreeId,
};

use super::queued_message::queued_message_origin;
use super::store::{
    AgentLogStore, AgentStore, InMemorySandboxStore, PageRequest, SandboxStore, WorkspaceStore,
    WorktreeStore,
};
use super::*;

const NOW: &str = "2026-09-05T00:00:00Z";

fn caller(subject: &str, allowed: bool) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new(allowed.then_some(Capability::UseOwnSandboxes)),
    )
}

fn sandbox(id: &str, owner: &str) -> Sandbox {
    Sandbox {
        id: SandboxId(id.into()),
        owner: SubjectId::new(owner),
        name: id.into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId(format!("profile-{id}")),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                nyxid_services: vec![],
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
        runtime: None,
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
        work: SandboxWorkState::new(SandboxWorkStep::None, NOW.into()),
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
    }
}

fn workspace(id: &str, sandbox_id: &str, owner: &str) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: SandboxId(sandbox_id.into()),
        owner: SubjectId::new(owner),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId(format!("profile-{id}")),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: id.into() },
                name: id.into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: id.into(),
        path: format!("/home/cma/{id}"),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("c".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(WorkspaceWorkStep::None, NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn worktree(
    id: &str,
    workspace_id: &str,
    sandbox_id: &str,
    agent_id: &str,
    owner: &str,
) -> Worktree {
    Worktree {
        id: WorktreeId(id.into()),
        workspace_id: WorkspaceId(workspace_id.into()),
        sandbox_id: SandboxId(sandbox_id.into()),
        owner: SubjectId::new(owner),
        name: format!("wt-{id}"),
        path: format!("/home/cma/{workspace_id}/.worktrees/{id}"),
        branch: format!("cma/{id}"),
        base_commit: "c".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(AgentId(agent_id.into())),
        revision: 1,
    }
}

fn agent(
    id: &str,
    worktree_id: &str,
    workspace_id: &str,
    sandbox_id: &str,
    owner: &str,
    status: AgentStatus,
) -> Agent {
    Agent {
        id: AgentId(id.into()),
        worktree_id: WorktreeId(worktree_id.into()),
        workspace_id: WorkspaceId(workspace_id.into()),
        sandbox_id: SandboxId(sandbox_id.into()),
        owner: SubjectId::new(owner),
        creation_key: format!("manual:{id}"),
        creation_fingerprint: "d".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId(format!("profile-{id}")),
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
        status,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: None,
            runtime_generation: None,
            last_seq: 1,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::new(AgentWorkStep::None, NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: None,
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 1,
    }
}

async fn insert_agent(store: &InMemorySandboxStore, agent: Agent, worktree: Worktree) -> Agent {
    store.create_worktree(worktree).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    store
        .append_agent_log(
            &agent.id,
            NOW.into(),
            AgentLogKind::Created {
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
            },
        )
        .await
        .unwrap();
    agent
}

async fn insert_hierarchy(
    store: &InMemorySandboxStore,
    agent_id: &str,
    worktree_id: &str,
    workspace_id: &str,
    sandbox_id: &str,
    owner: &str,
    status: AgentStatus,
) -> Agent {
    if store
        .get_sandbox(&SandboxId(sandbox_id.into()))
        .await
        .unwrap()
        .is_none()
    {
        store
            .create_sandbox(sandbox(sandbox_id, owner))
            .await
            .unwrap();
    }
    if store
        .get_workspace(&WorkspaceId(workspace_id.into()))
        .await
        .unwrap()
        .is_none()
    {
        store
            .create_workspace(workspace(workspace_id, sandbox_id, owner))
            .await
            .unwrap();
    }
    insert_agent(
        store,
        agent(
            agent_id,
            worktree_id,
            workspace_id,
            sandbox_id,
            owner,
            status,
        ),
        worktree(worktree_id, workspace_id, sandbox_id, agent_id, owner),
    )
    .await
}

#[derive(Clone)]
struct StubResources {
    response: Arc<Mutex<Result<SandboxResourceReading, SandboxResourceReadError>>>,
    seen: Arc<Mutex<Vec<SandboxId>>>,
}

impl StubResources {
    fn reporting(reading: SandboxResourceReading) -> Self {
        Self {
            response: Arc::new(Mutex::new(Ok(reading))),
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl SandboxResourceReader for StubResources {
    async fn sandbox_resources(
        &self,
        sandbox: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        self.seen.lock().unwrap().push(sandbox.id.clone());
        self.response.lock().unwrap().clone()
    }
}

fn service(store: Arc<InMemorySandboxStore>) -> Arc<AgentReadService> {
    AgentReadService::new(
        store,
        Arc::new(StubResources::reporting(SandboxResourceReading::default())),
    )
}

async fn replace_history(
    store: &InMemorySandboxStore,
    mut agent: Agent,
    kinds: Vec<AgentLogKind>,
    conversation_id: Option<&str>,
    generation: Option<u64>,
    active_turn: Option<u64>,
) -> Agent {
    agent.conversation.conversation_id = conversation_id.map(str::to_owned);
    agent.conversation.runtime_generation = generation;
    agent.conversation.active_turn = active_turn;
    agent.conversation.last_seq = kinds.len() as u64 + 1;
    agent.status = if active_turn.is_some() {
        AgentStatus::Working
    } else if conversation_id.is_some() {
        AgentStatus::Ready
    } else {
        agent.status
    };
    agent.revision += 1;
    store.save_agent(1, agent.clone()).await.unwrap();
    for kind in kinds {
        store
            .append_agent_log(&agent.id, NOW.into(), kind)
            .await
            .unwrap();
    }
    agent
}
