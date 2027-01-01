//! Shared in-memory hierarchy and command admission fixtures for domain tests.
use crate::sandbox::agent_io::AgentCommandPolicy as _;
use super::{
    agent_io::*,
    store::{
        AgentLogStore, AgentStore, InMemorySandboxStore, SandboxMutationGuard, SandboxStore,
        WorkspaceStore, WorktreeStore,
    },
    *,
};
use crate::resource_access::*;
use crate::{
    profiles::{
        AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
        SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort, WorkspaceLocation,
        WorkspaceProfileContent, WorkspaceProfileSnapshot,
    },
    AgentId, AgentProfileId, Authorization, Caller, Capability, RuntimeCapabilities,
    RuntimeCapability, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorkspaceProfileId,
    WorktreeId,
};
use async_trait::async_trait;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime},
};
use tokio::sync::Notify;

use crate::ids::{AgentCommandId, AgentResponseId};

#[path = "agent_reads_tests/resource_access_tests/service_tests/reads/response_observation_fixture.rs"]
mod response_observation;
pub use response_observation::CountedAccess;

impl ResourceAccessService {
    pub async fn authorize_guild_launch_for_test(
        &self,
        owner: &SubjectId,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_guild_launch(owner, target, capability).await
    }

    pub async fn authorize_with_deferred_opening_for_test(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_for_purpose_with_opening_standing(
            context, credential, target, capability, purpose, None,
        )
        .await
    }
}

pub const NOW: &str = "2026-09-05T00:00:00Z";

pub fn caller(subject: &str, allowed: bool) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new(allowed.then_some(Capability::UseOwnSandboxes)),
    )
}

pub fn sandbox(id: &str, owner: &str) -> Sandbox {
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
    }
}

pub fn workspace(id: &str, sandbox_id: &str, owner: &str) -> Workspace {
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
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub fn worktree(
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

pub fn agent(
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
        work: AgentWorkState::settled(NOW.into()),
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

pub async fn insert_agent(store: &InMemorySandboxStore, agent: Agent, worktree: Worktree) -> Agent {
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

pub async fn insert_hierarchy(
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

pub fn context(subject: &str) -> CallerContext {
    CallerContext {
        credential_source: crate::resource_access::CredentialSource::Retained,
        caller: caller(subject, true),
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: SubjectId::new(subject),
            credential_id: "exact-request".into(),
        },
        actor: ResourceActor::Api {
            subject: SubjectId::new(subject),
            delegation_id: None,
        },
        memberships: Vec::new(),
    }
}

pub struct Authority {
    pub submitter: SubjectId,
    pub answer: Mutex<Result<AgentAuthorizationRevision, CommandAuthorizationError>>,
    pub calls: AtomicUsize,
    pub membership: Mutex<Result<OrganizationRole, MembershipError>>,
    pub lifetime: Duration,
    pub gate: Option<(Arc<Notify>, Arc<Notify>)>,
}
impl Authority {
    pub fn new() -> Self {
        Self {
            submitter: SubjectId::new("owner"),
            answer: Mutex::new(Ok(AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "exact-personal-custody".into(),
                policy_revision: 1,
                grant_revision: None,
            })),
            calls: AtomicUsize::new(0),
            membership: Mutex::new(Ok(OrganizationRole::Viewer)),
            lifetime: MAX_MEMBERSHIP_AGE,
            gate: None,
        }
    }
}
#[async_trait]
impl AgentCommandAdmissionAuthority for Authority {
    async fn control_receipt_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.command_admission_authority(context, credential, owner)
            .await
    }

    async fn command_admission_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        assert_eq!(credential, "selected-credential");
        assert_eq!(context.caller.subject, self.submitter);
        assert_eq!(
            owner,
            &AgentOwner::Person {
                subject: SubjectId::new("owner")
            }
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some((entered, release)) = &self.gate {
            entered.notify_one();
            release.notified().await;
        }
        self.answer.lock().unwrap().clone()
    }
}
#[async_trait]
impl OrganizationAuthority for Authority {
    async fn organization_context(
        &self,
        caller: &Caller,
        credential: &str,
        org: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        assert_eq!(credential, "selected-credential");
        let role = self.membership.lock().unwrap().clone()?;
        let mut context = context(caller.subject.as_str());
        let now = SystemTime::now();
        context.memberships.push(OrganizationMembership::new(
            context.credential.clone(),
            org.clone(),
            role,
            now,
            now + self.lifetime,
        )?);
        Ok(context)
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("inventory cannot establish command authority")
    }
}

pub async fn setup(
    authority: Authority,
) -> (
    Arc<InMemorySandboxStore>,
    Arc<AgentCommandService>,
    Arc<Authority>,
    Agent,
) {
    let store = Arc::new(InMemorySandboxStore::default());
    let agent = insert_hierarchy(
        &store,
        "agent",
        "worktree",
        "workspace",
        "sandbox",
        "owner",
        AgentStatus::Starting,
    )
    .await;
    let authority = Arc::new(authority);
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let service = AgentCommandService::new(store.clone(), access, authority.clone())
        .with_task_experience(Arc::new(
            serde_json::from_value(serde_json::json!({
                "mode": "all", "accounts": [], "capabilities": ["suggested_followup_admission"]
            }))
            .unwrap(),
        ));
    (store, service, authority, agent)
}

pub async fn execution_fixture(
    lifetime: Duration,
) -> (
    Arc<InMemorySandboxStore>,
    ResourceAccessService,
    Arc<Authority>,
    Agent,
) {
    let mut authority = Authority::new();
    authority.lifetime = lifetime;
    *authority.membership.lock().unwrap() = Ok(OrganizationRole::Admin);
    let (store, _, authority, mut agent) = setup(authority).await;
    let revision = agent.revision;
    agent.status = AgentStatus::Ready;
    agent.ready_at = Some(NOW.into());
    agent.conversation.conversation_id = Some("retained-conversation".into());
    agent.conversation.runtime_generation = Some(3);
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    let access = ResourceAccessService::new(store.clone(), authority.clone());
    (store, access, authority, agent)
}

pub async fn queue(
    store: &InMemorySandboxStore,
    agent: &Agent,
    actor: &str,
    key: &str,
) -> AdmittedAgentCommand {
    let target = ResourceTarget::Agent {
        agent_id: agent.id.clone(),
    };
    let snapshot = store.resource_access_snapshot(&target).await.unwrap();
    let now = SystemTime::now();
    let command = AgentCommand::message("shared execution");
    let reservation = store
        .reserve_command(CommandReservation {
            binding: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId::generate(),
                agent_id: agent.id.clone(),
                owner: snapshot.scope(&target).unwrap().owner,
                actor: context(actor).actor,
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: "test".into(),
                },
                correlation_id: "test".into(),
                request_fingerprint: command.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "actual-admin-custody".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            key_sha256: command_key_digest(key).unwrap(),
            response_id: Some(AgentResponseId::generate()),
            admitted_at: crate::rfc3339_at(now),
            queue_deadline: crate::rfc3339_at(now + Duration::from_secs(300)),
            queue_capacity: 16,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(&snapshot.lineage.sandbox),
            policy: snapshot.fence(),
            authority_deadline: None,
            admission_audit: None,
        })
        .await
        .unwrap();
    let CommandReservationResult::Created(command) = reservation else {
        panic!("expected a new command");
    };
    *command
}

pub fn retained_agent(id: &str, conversation_id: &str, seq: u64) -> Agent {
    Agent {
        id: AgentId(id.into()),
        worktree_id: WorktreeId(format!("wkt_{id}")),
        workspace_id: WorkspaceId(format!("wks_{id}")),
        sandbox_id: SandboxId("sbx_lifecycle".into()),
        owner: SubjectId("owner".into()),
        creation_key: format!("create-{id}"),
        creation_fingerprint: "c".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_lifecycle".into()),
            revision: 2,
            digest: "d".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: vec![],
                system_prompt: String::new(),
            },
        },
        capabilities: crate::RuntimeCapabilities::new([crate::RuntimeCapability::Conversation]),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some(conversation_id.into()),
            runtime_generation: Some(4),
            last_seq: seq,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled("2026-09-05T00:15:00Z".into()),
        failure: None,
        title: Some("Private title".into()),
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: "2026-09-05T00:15:00Z".into(),
        ready_at: Some("2026-09-05T00:00:01Z".into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 5,
    }
}

#[path = "command_test_support/binding_fixture.rs"]
pub mod binding_fixture;
