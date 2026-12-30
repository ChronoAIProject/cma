pub(super) use std::sync::{Arc, Mutex};

pub(super) use async_trait::async_trait;
use layer2_core::profiles::PublicValueTestScanner;

pub(super) use layer2_core::profiles::{
    AgentProfile, AgentProfileContent, AgentProfileRef, AgentProfileSnapshot, AgentProfileStore,
    AgentProvider, EnvironmentVariable, InMemoryProfileStore, ModelAccess, PermissionLevel,
    ProfileCapacityBounds, ProfileVisibility, SandboxProfile, SandboxProfileContent,
    SandboxProfileRef, SandboxProfileSnapshot, SandboxProfileStore, ThinkingEffort,
    WorkspaceLocation, WorkspaceProfile, WorkspaceProfileContent, WorkspaceProfileRef,
    WorkspaceProfileSnapshot, WorkspaceProfileStore,
};
pub(super) use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, AgentWorkState, ConversationState, FirstMessageDelivery,
    FirstMessageRecord, Sandbox, SandboxCredentialState, SandboxLimits, SandboxOrigin,
    SandboxSignInState, SandboxStatus, SandboxWorkState, TypedFailure, Workspace, WorkspaceOrigin,
    WorkspaceSource, WorkspaceStatus, WorkspaceWorkState,
};
pub(super) use layer2_core::{
    AgentId, Authorization, Caller, Capability, LaunchId, RuntimeCapabilities, RuntimeCapability,
    SandboxId, ServiceId, SubjectId, WorkspaceId, WorktreeId,
};

pub(super) use cma_trigger::*;
pub(super) use layer2_core::trigger_domain::*;

pub(super) const NOW: &str = "2026-09-05T00:00:00Z";
pub(super) const PUBLISHED: &str = "2026-09-05T00:01:00Z";
pub(super) const VISITOR: &str = "visitor";
pub(super) const PUBLISHER: &str = "publisher";

#[derive(Clone, Copy, Debug)]
pub(super) enum ExistingContext {
    Nothing,
    SandboxPaused,
    Workspace,
    LiveAgent,
    StoppedAgent,
}

#[derive(Default)]
pub(super) struct ContextState {
    pub(super) sandbox: Option<Sandbox>,
    pub(super) workspace: Option<Workspace>,
    pub(super) agent: Option<Agent>,
    pub(super) prepared_agents: std::collections::BTreeMap<AgentId, Agent>,
    pub(super) sandbox_reads: usize,
    pub(super) workspace_reads: usize,
    pub(super) agent_reads: usize,
}

#[derive(Clone, Default)]
pub(super) struct StubContextReader {
    pub(super) state: Arc<Mutex<ContextState>>,
}

impl StubContextReader {
    pub(super) fn replace(
        &self,
        sandbox: Option<Sandbox>,
        workspace: Option<Workspace>,
        agent: Option<Agent>,
    ) {
        let mut state = self.state.lock().unwrap();
        state.sandbox = sandbox;
        state.workspace = workspace;
        state.agent = agent;
        state.sandbox_reads = 0;
        state.workspace_reads = 0;
        state.agent_reads = 0;
    }

    pub(super) fn reads(&self) -> (usize, usize, usize) {
        let state = self.state.lock().unwrap();
        (
            state.sandbox_reads,
            state.workspace_reads,
            state.agent_reads,
        )
    }
}

#[async_trait]
impl LaunchContextReader for StubContextReader {
    async fn owned_sandbox(
        &self,
        owner: &SubjectId,
        id: &SandboxId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .sandbox
            .as_ref()
            .filter(|sandbox| sandbox.owner == *owner && sandbox.id == *id)
            .cloned())
    }
    async fn owned_agent(
        &self,
        owner: &SubjectId,
        id: &AgentId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .prepared_agents
            .get(id)
            .filter(|agent| agent.owner == *owner)
            .cloned())
    }

    async fn newest_matching_sandbox(
        &self,
        _owner: &SubjectId,
        _profile_id: &layer2_core::SandboxProfileId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        let mut state = self.state.lock().unwrap();
        state.sandbox_reads += 1;
        Ok(state.sandbox.clone())
    }

    async fn matching_workspace(
        &self,
        _owner: &SubjectId,
        _sandbox_id: &SandboxId,
        _profile_id: &layer2_core::WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResolutionError> {
        let mut state = self.state.lock().unwrap();
        state.workspace_reads += 1;
        Ok(state.workspace.clone())
    }

    async fn newest_live_trigger_agent(
        &self,
        _owner: &SubjectId,
        _trigger_id: &TriggerId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        let mut state = self.state.lock().unwrap();
        state.agent_reads += 1;
        Ok(state.agent.clone())
    }
}

#[derive(Default)]
pub(super) struct BrokerState {
    pub(super) requirements: Vec<ServiceRequirement>,
    pub(super) calls: usize,
    pub(super) unavailable: bool,
}

#[derive(Clone, Default)]
pub(super) struct StubBroker {
    pub(super) state: Arc<Mutex<BrokerState>>,
}

impl StubBroker {
    pub(super) fn set(&self, requirements: Vec<ServiceRequirement>) {
        self.state.lock().unwrap().requirements = requirements;
    }

    pub(super) fn calls(&self) -> usize {
        self.state.lock().unwrap().calls
    }

    pub(super) fn set_unavailable(&self, unavailable: bool) {
        self.state.lock().unwrap().unavailable = unavailable;
    }
}

#[async_trait]
impl ServiceConnectionBroker for StubBroker {
    async fn requirements(
        &self,
        _owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, ServiceConnectionError> {
        let mut state = self.state.lock().unwrap();
        state.calls += 1;
        if state.unavailable {
            return Err(ServiceConnectionError::Unavailable("offline".into()));
        }
        let mut requirements = state.requirements.clone();
        let public = ServiceId::new(AgentProvider::default().connection_services().managed);
        // These fixtures have an already-connected managed model provider.
        // Individual tests can override it explicitly with a missing state.
        if services.contains(&public)
            && !requirements
                .iter()
                .any(|requirement| requirement.service == public)
        {
            requirements.push(ServiceRequirement {
                service: public,
                state: ServiceRequirementState::Satisfied,
            });
        }
        Ok(requirements)
    }

    async fn create_handoff(
        &self,
        _owner: &SubjectId,
        _service: &ServiceId,
        _intent_id: &str,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        Err(ServiceConnectionError::Refused)
    }

    async fn handoff_state(
        &self,
        _owner: &SubjectId,
        _external_id: &str,
        _service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        Err(ServiceConnectionError::Refused)
    }
}

pub(super) struct Fixture {
    pub(super) profiles: Arc<InMemoryProfileStore>,
    pub(super) definitions: Arc<InMemoryTriggerStore>,
    pub(super) launches: Arc<InMemoryLaunchStore>,
    pub(super) contexts: Arc<StubContextReader>,
    pub(super) broker: Arc<StubBroker>,
    pub(super) service: Arc<LaunchService>,
    pub(super) public: PublicTrigger,
    pub(super) resolved_profiles: ResolvedTriggerProfiles,
    pub(super) caller: Caller,
}

impl Fixture {
    pub(super) fn request(&self, key: impl Into<String>) -> CreateOrResumeLaunch {
        CreateOrResumeLaunch {
            placement_id: None,
            referrer_origin: None,
            start_if_ready: false,
            choice: None,
            idempotency_key: key.into(),
        }
    }

    pub(super) fn service_with_policy(&self, policy: LaunchPolicy) -> Arc<LaunchService> {
        LaunchService::new(
            self.definitions.clone(),
            self.profiles.clone(),
            self.launches.clone(),
            self.contexts.clone(),
            self.broker.clone(),
            Arc::new(policy),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        )
    }

    pub(super) async fn stats(&self) -> TriggerStats {
        self.definitions
            .trigger(&self.public.trigger_id, &self.public.owner)
            .await
            .unwrap()
            .unwrap()
            .stats
    }

    pub(super) fn set_context(&self, scenario: ExistingContext) {
        let sandbox_status = if matches!(scenario, ExistingContext::SandboxPaused) {
            SandboxStatus::Paused
        } else {
            SandboxStatus::Active
        };
        let sandbox = (!matches!(scenario, ExistingContext::Nothing))
            .then(|| sandbox(&self.resolved_profiles, sandbox_status));
        let workspace = matches!(
            scenario,
            ExistingContext::Workspace | ExistingContext::LiveAgent | ExistingContext::StoppedAgent
        )
        .then(|| workspace(&self.resolved_profiles));
        let agent = matches!(scenario, ExistingContext::LiveAgent).then(|| {
            agent(
                &self.resolved_profiles,
                &self.public.trigger_id,
                AgentStatus::Ready,
            )
        });
        self.contexts.replace(sandbox, workspace, agent);
    }
}

pub(super) fn default_reuse() -> ReusePolicy {
    ReusePolicy {
        sandbox: SandboxReusePolicy::ReuseExisting,
        workspace: WorkspaceReusePolicy::ReuseExisting,
        agent: AgentReusePolicy::ResumeExisting,
    }
}

pub(super) async fn fixture(
    reuse: ReusePolicy,
    sandbox_owner: &str,
    unsafe_sandbox: bool,
    always_review: bool,
    services: Vec<ServiceId>,
) -> Fixture {
    fixture_with_workspace_setup(
        reuse,
        sandbox_owner,
        unsafe_sandbox,
        always_review,
        services,
        false,
    )
    .await
}

pub(super) async fn fixture_with_workspace_setup(
    reuse: ReusePolicy,
    sandbox_owner: &str,
    unsafe_sandbox: bool,
    always_review: bool,
    services: Vec<ServiceId>,
    workspace_setup: bool,
) -> Fixture {
    fixture_with_workspace_configuration(
        reuse,
        sandbox_owner,
        unsafe_sandbox,
        always_review,
        services,
        workspace_setup,
        true,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn fixture_with_workspace_configuration(
    reuse: ReusePolicy,
    sandbox_owner: &str,
    unsafe_sandbox: bool,
    always_review: bool,
    services: Vec<ServiceId>,
    workspace_setup: bool,
    workspace_nested: bool,
    repository_workspace: bool,
) -> Fixture {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let agent_reference = publish_agent(&profiles).await;
    let workspace_reference = publish_workspace(
        &profiles,
        agent_reference.clone(),
        workspace_setup,
        repository_workspace,
    )
    .await;
    let sandbox_reference = publish_sandbox(
        &profiles,
        sandbox_owner,
        unsafe_sandbox,
        services.clone(),
        workspace_reference.clone(),
        workspace_nested,
    )
    .await;
    let target = TriggerTarget {
        sandbox_profile: sandbox_reference,
        workspace_profile: workspace_reference,
        agent_profile: agent_reference,
        inline: None,
    };
    let resolver: Arc<dyn TriggerProfileResolver> = profiles.clone();
    let definitions = Arc::new(InMemoryTriggerStore::new(resolver));
    let trigger = Trigger::new(
        TriggerId::generate(),
        SubjectId::new(PUBLISHER),
        TriggerContent {
            presentation: Presentation {
                title: "Launch a proof agent".into(),
                description: String::new(),
                button_label: ButtonLabel::OpenInCma,
                theme: Theme::Auto,
                signup_hint: None,
            },
            target,
            reuse,
            first_message: "a".repeat(160),
            quick_messages: Vec::new(),
            consent: TriggerConsent { always_review },
        },
        NOW.into(),
    )
    .unwrap();
    let trigger_id = trigger.id.clone();
    definitions.create_trigger(trigger).await.unwrap();
    let public = definitions
        .publish_trigger(&trigger_id, &SubjectId::new(PUBLISHER), 1, PUBLISHED.into())
        .await
        .unwrap();
    let resolved_profiles = profiles
        .read_trigger_profiles(&public.revision.content.target)
        .await
        .unwrap();
    let launches = Arc::new(InMemoryLaunchStore::new(definitions.clone()));
    let contexts = Arc::new(StubContextReader::default());
    let broker = Arc::new(StubBroker::default());
    broker.set(
        services
            .iter()
            .map(|service| ServiceRequirement {
                service: service.clone(),
                state: ServiceRequirementState::Satisfied,
            })
            .collect(),
    );
    let policy = Arc::new(LaunchPolicy {
        enabled: true,
        orchestration_paused: false,
        visitor_launches_per_day: 5,
    });
    let service = LaunchService::new(
        definitions.clone(),
        profiles.clone(),
        launches.clone(),
        contexts.clone(),
        broker.clone(),
        policy,
        Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    Fixture {
        profiles,
        definitions,
        launches,
        contexts,
        broker,
        service,
        public,
        resolved_profiles,
        caller: launcher(VISITOR),
    }
}

pub(super) async fn publish_agent(profiles: &InMemoryProfileStore) -> AgentProfileRef {
    let profile = AgentProfile {
        internal: false,
        id: layer2_core::AgentProfileId("agp_launch_agent".into()),
        owner: SubjectId::new(PUBLISHER),
        name: "Launch Agent".into(),
        description: String::new(),
        visibility: ProfileVisibility::Public,
        forked_from: None,
        uses_count: 0,
        draft: AgentProfileContent {
            isolated_agent: false,
            model: None,
            thinking_effort: ThinkingEffort::Medium,
            permission_level: PermissionLevel::Guarded,
            skills: vec![],
            system_prompt: String::new(),
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    };
    let id = profile.id.clone();
    profiles.create_agent_profile(profile).await.unwrap();
    profiles
        .publish_agent_profile(&id, 1, PUBLISHED.into())
        .await
        .unwrap();
    AgentProfileRef::new(id, 1)
}

pub(super) async fn publish_workspace(
    profiles: &InMemoryProfileStore,
    agent: AgentProfileRef,
    setup: bool,
    repository: bool,
) -> WorkspaceProfileRef {
    let (location, name) = if repository {
        (
            WorkspaceLocation::GitRepository {
                url: "https://github.com/chronoai/launch-repo.git".into(),
                reference: None,
            },
            String::new(),
        )
    } else {
        (
            WorkspaceLocation::Directory {
                name: "launch".into(),
            },
            "launch".into(),
        )
    };
    let profile = WorkspaceProfile {
        internal: false,
        id: layer2_core::WorkspaceProfileId("wkp_launch_workspace".into()),
        owner: SubjectId::new(PUBLISHER),
        name: "Launch Workspace".into(),
        description: String::new(),
        visibility: ProfileVisibility::Public,
        forked_from: None,
        uses_count: 0,
        draft: WorkspaceProfileContent {
            location,
            name,
            setup_commands: setup
                .then(|| "prepare-workspace".into())
                .into_iter()
                .collect(),
            agent_profiles: vec![agent],
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    };
    let id = profile.id.clone();
    profiles.create_workspace_profile(profile).await.unwrap();
    profiles
        .publish_workspace_profile(&id, 1, PUBLISHED.into())
        .await
        .unwrap();
    WorkspaceProfileRef::new(id, 1)
}

pub(super) async fn publish_sandbox(
    profiles: &InMemoryProfileStore,
    owner: &str,
    unsafe_profile: bool,
    services: Vec<ServiceId>,
    workspace: WorkspaceProfileRef,
    workspace_nested: bool,
) -> SandboxProfileRef {
    let profile = SandboxProfile {
        internal: false,
        availability: Default::default(),
        id: layer2_core::SandboxProfileId("sbp_launch_sandbox".into()),
        owner: SubjectId::new(owner),
        name: "Launch Sandbox".into(),
        description: String::new(),
        visibility: ProfileVisibility::Public,
        forked_from: None,
        uses_count: 0,
        draft: SandboxProfileContent {
            runtime_image: None,
            cpu_millis: 1_000,
            memory_mib: 2_048,
            service_scopes: services,
            agent_provider: AgentProvider::default(),
            model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 4,
            max_agents_per_workspace: 4,
            workspace_profiles: workspace_nested.then_some(workspace).into_iter().collect(),
            software_install_commands: unsafe_profile
                .then(|| "install-tool".into())
                .into_iter()
                .collect(),
            environment_variables: unsafe_profile
                .then(|| EnvironmentVariable {
                    name: "TOOL_PATH".into(),
                    value: "/opt/tool".into(),
                })
                .into_iter()
                .collect(),
        },
        draft_version: 1,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
    };
    let id = profile.id.clone();
    profiles.create_sandbox_profile(profile).await.unwrap();
    profiles
        .publish_sandbox_profile(
            &id,
            1,
            PUBLISHED.into(),
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &PublicValueTestScanner([]),
        )
        .await
        .unwrap();
    SandboxProfileRef::new(id, 1)
}

pub(super) fn sandbox(profiles: &ResolvedTriggerProfiles, status: SandboxStatus) -> Sandbox {
    Sandbox {
        id: SandboxId("sbx_launch".into()),
        owner: SubjectId::new(VISITOR),
        name: "launch".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot::from(&profiles.sandbox),
        status,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: profiles.sandbox.content.service_scopes.clone(),
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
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

pub(super) fn workspace(profiles: &ResolvedTriggerProfiles) -> Workspace {
    Workspace {
        id: WorkspaceId("wks_launch".into()),
        sandbox_id: SandboxId("sbx_launch".into()),
        owner: SubjectId::new(VISITOR),
        origin: WorkspaceOrigin::SandboxProfile { index: 0 },
        profile: WorkspaceProfileSnapshot::from(&profiles.workspace),
        name: "launch".into(),
        path: "/home/cma/launch".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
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

pub(super) fn agent(
    profiles: &ResolvedTriggerProfiles,
    trigger_id: &TriggerId,
    status: AgentStatus,
) -> Agent {
    Agent {
        id: AgentId("agt_launch".into()),
        worktree_id: WorktreeId("wkt_launch".into()),
        workspace_id: WorkspaceId("wks_launch".into()),
        sandbox_id: SandboxId("sbx_launch".into()),
        owner: SubjectId::new(VISITOR),
        creation_key: "trigger-key".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot::from(&profiles.agent),
        capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        status,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some("conversation".into()),
            runtime_generation: Some(1),
            last_seq: 1,
            first_message: Some(FirstMessageRecord::new("existing", "e".repeat(160), NOW).unwrap()),
            active_turn: None,
            operation: None,
            queued_messages: vec![],
        },
        work: AgentWorkState::settled(NOW.into()),
        failure: None,
        title: Some("Existing Agent".into()),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: (status == AgentStatus::Stopped).then(|| NOW.into()),
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Trigger {
            trigger_id: trigger_id.to_string(),
            launch_id: "lch_existing".into(),
        },
        revision: 1,
    }
}

pub(super) fn launcher(subject: &str) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new([Capability::LaunchTriggers]),
    )
}

pub(super) fn requirement(service: &str, state: ServiceRequirementState) -> ServiceRequirement {
    ServiceRequirement {
        service: ServiceId::new(service),
        state,
    }
}
