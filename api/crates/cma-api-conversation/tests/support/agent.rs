use std::sync::Arc;

use axum::{body::Body, http::Request, Router};
use cma_api_conversation::{agent_v2, agui, responses};
use cma_api_rest::{agent_page::AgentPageOrigin, AgentConversationState, AuthenticatedSubject};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    profiles::{
        content_digest, store::InMemoryProfileStore, AgentProfileRef, AgentProvider,
        ProfileCapacityBounds, SandboxProfileRef, WorkspaceProfileRef,
    },
    resource_access::{
        CallerContext, CredentialContext, CredentialSource, MembershipError, OrganizationAuthority,
        OrganizationChoice, ResourceAccessService, ResourceActor, ResourcePolicyFence,
    },
    sandbox::{
        agent_io::{
            command_key_digest, AgentAuthorizationRevision, AgentCommand,
            AgentCommandAdmissionAuthority, AgentCommandEnvelope, AgentCommandService,
            AgentCommandSource, AgentCommandStore, AgentOwner, AgentSourceKind,
            CommandAuthorizationError, CommandReservation, AGENT_IO_SCHEMA_VERSION,
        },
        binding::{
            map_profile, BindingAccessService, BindingConversation, BindingPrincipal, BindingState,
            BindingStore, BindingWork, ProviderBinding,
        },
        store::{InMemorySandboxStore, SandboxMutationGuard, SandboxStore, WorkspaceStore},
        AgentContextService, AgentOperationService, AgentReadService, AgentRuntimeConnection,
        AgentRuntimeError, AgentRuntimeRegistry, AgentRuntimeTarget, AgentService, AgentStatus,
        FixedSandboxCredentialPrerequisite, Sandbox, SandboxPolicy, SandboxResourceReadError,
        SandboxResourceReader, SandboxResourceReading, SandboxService, WorkspaceService,
    },
    AgentId, Authorization, Caller, Capability, PlatformDefaults, SubjectId,
};

#[path = "../../../cma-api-rest/tests/support/agent_records.rs"]
mod records;

pub(crate) const EVENTS: &str = "/api/v2/agents/agt_fixture/events";

async fn seed_response(
    store: &InMemorySandboxStore,
    sandbox: &Sandbox,
    agent: &layer2_core::sandbox::Agent,
) {
    let command = AgentCommand::message("fixture turn");
    store
        .reserve_command(CommandReservation {
            binding: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId("cmd_replay_fixture".into()),
                agent_id: agent.id.clone(),
                owner: AgentOwner::Person {
                    subject: agent.owner.clone(),
                },
                actor: ResourceActor::Api {
                    subject: agent.owner.clone(),
                    delegation_id: None,
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: "fixture".into(),
                },
                correlation_id: "fixture-replay".into(),
                request_fingerprint: command.fingerprint().unwrap(),
                command,
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "test-custody".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
            },
            key_sha256: command_key_digest("fixture-replay").unwrap(),
            response_id: Some(AgentResponseId("resp_fixture".into())),
            admitted_at: records::NOW.into(),
            queue_deadline: "2030-09-05T00:00:00Z".into(),
            queue_capacity: 64,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(sandbox),
            policy: ResourcePolicyFence {
                sandbox_id: sandbox.id.clone(),
                sandbox_created_at: sandbox.created_at.clone(),
                policy_revision: 0,
            },
            authority_deadline: None,
            admission_audit: None,
        })
        .await
        .unwrap();
}

struct ReadOnly;

#[async_trait::async_trait]
impl SandboxResourceReader for ReadOnly {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        panic!("event replay must not inspect live runtime resources")
    }
}

#[async_trait::async_trait]
impl OrganizationAuthority for ReadOnly {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("the fixture uses personal ownership")
    }

    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        panic!("the fixture uses personal ownership")
    }
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for ReadOnly {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        panic!("event replay uses durable state")
    }

    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        panic!("event replay does not fence the runtime")
    }
}

#[async_trait::async_trait]
impl AgentCommandAdmissionAuthority for ReadOnly {
    async fn command_admission_authority(
        &self,
        _: &CallerContext,
        _: &str,
        _: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        panic!("event replay does not admit commands")
    }
}

pub(crate) fn ui_router(flag: bool, responses: bool, controls: bool, recorder: bool) -> Router {
    let store = Arc::new(InMemorySandboxStore::default());
    let ports = Arc::new(ReadOnly);
    let access = Arc::new(ResourceAccessService::new(store.clone(), ports.clone()));
    let reads =
        AgentReadService::new(store.clone(), ports.clone()).with_resource_access(access.clone());
    let commands = AgentCommandService::new(store.clone(), access, ports);
    let policy = serde_json::from_value(serde_json::json!({
        "mode": "accounts",
        "accounts": [records::OWNER],
        "capabilities": ["task_home_admission", "browser_takeover"]
    }))
    .unwrap();
    let mut state = agent_v2::AgentV2State::new(reads, commands)
        .with_ui_transport(
            flag,
            agent_v2::UiTransportDependencies {
                responses,
                controls,
            },
        )
        .with_task_experience(Arc::new(policy))
        .with_event_wake(true, std::time::Duration::ZERO);
    if recorder {
        state = state.with_updates(layer2_core::sandbox::DurableAgentUpdateRecorder::new(store));
    }
    agent_v2::router(state)
}

pub(crate) async fn router(seed_paged_response: bool) -> Router {
    router_with_history(seed_paged_response, vec![]).await
}

pub(crate) async fn router_with_history(
    seed_paged_response: bool,
    history: Vec<layer2_core::sandbox::AgentLogKind>,
) -> Router {
    router_with_store(
        Arc::new(InMemorySandboxStore::default()),
        seed_paged_response,
        None,
        history,
        None,
        None,
    )
    .await
}

pub(crate) async fn live_router(source: Arc<dyn layer2_core::sandbox::AgentLiveSource>) -> Router {
    use layer2_core::sandbox::AgentLogKind;

    router_with_store(
        Arc::new(InMemorySandboxStore::default()),
        false,
        None,
        vec![
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                origin_key: None,
                model: None,
            },
            AgentLogKind::OwnerMessage {
                content: "test".into(),
            },
            AgentLogKind::AgentMessage {
                content: "committed".into(),
            },
        ],
        Some(source),
        None,
    )
    .await
}

pub(crate) async fn binding_router() -> (Router, BindingPrincipal) {
    let store = Arc::new(InMemorySandboxStore::default());
    let provider = AgentProvider::default();
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {"name": "responses", "owner": {"kind": "human", "subject": records::OWNER}, "provider": "registered"},
        "model": {"access": "managed", "service": provider.connection_services().managed, "api_type": "responses", "model": "test", "thinking_effort": "medium"},
        "permission": {"action_mode": "guarded"},
        "context": {},
        "environment": {"size": {"cpu_cores": 1, "memory_gib": 2}, "workspace": {"type": "directory", "name": "project"}}
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &digest,
        provider,
        "responses",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8000,
            min_memory_mib: 512,
            max_memory_mib: 16384,
        },
    )
    .unwrap();
    let mut binding = ProviderBinding::new(
        "binding-responses".into(),
        SubjectId::new("manager"),
        plan,
        "a".repeat(64),
        records::NOW.into(),
    )
    .unwrap();
    store.save_binding(None, binding.clone()).await.unwrap();
    binding.state = BindingState::Ready;
    binding.work = BindingWork::Idle;
    binding.advance_revision(records::NOW.into()).unwrap();
    store.save_binding(Some(1), binding.clone()).await.unwrap();
    let conversation = BindingConversation::new(
        &binding,
        "conversation-external".into(),
        records::NOW.into(),
    )
    .unwrap();
    store
        .save_binding_conversation(binding.revision, None, conversation)
        .await
        .unwrap();
    let bindings = BindingAccessService::new(store.clone());
    let principal = bindings
        .authenticate(&binding.key_sha256)
        .await
        .unwrap()
        .unwrap();
    (
        router_with_store(store, false, Some(bindings), vec![], None, None).await,
        principal,
    )
}

pub(crate) async fn review_router(origin: &str, buffered: bool) -> Router {
    router_with_store(
        Arc::new(InMemorySandboxStore::default()),
        false,
        None,
        vec![],
        None,
        Some((origin, buffered)),
    )
    .await
}

async fn router_with_store(
    store: Arc<InMemorySandboxStore>,
    seed_paged_response: bool,
    bindings: Option<Arc<BindingAccessService>>,
    history: Vec<layer2_core::sandbox::AgentLogKind>,
    source: Option<Arc<dyn layer2_core::sandbox::AgentLiveSource>>,
    review: Option<(&str, bool)>,
) -> Router {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let sandbox = records::sandbox("sbx_route", records::OWNER);
    let workspace = records::workspace("wks_route", "sbx_route", records::OWNER);
    let head = 2 + u64::try_from(history.len()).unwrap();
    let agent = if source.is_some() {
        records::seeded_agent("agt_fixture", AgentStatus::Working, head, Some(3))
    } else {
        records::seeded_agent("agt_fixture", AgentStatus::Ready, head, None)
    };
    let defaults = PlatformDefaults {
        sandbox_profile: SandboxProfileRef::new(sandbox.profile.id.clone(), 3),
        workspace_profile: WorkspaceProfileRef::new(workspace.profile.id.clone(), 2),
        agent_profile: AgentProfileRef::new(agent.profile.id.clone(), 1),
    };
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store.create_workspace(workspace).await.unwrap();
    records::insert_agent(&store, agent.clone(), history).await;
    if seed_paged_response {
        seed_response(&store, &sandbox, &agent).await;
    }
    let ports = Arc::new(ReadOnly);
    let access = Arc::new(ResourceAccessService::new(store.clone(), ports.clone()));
    let reads =
        AgentReadService::new(store.clone(), ports.clone()).with_resource_access(access.clone());
    let commands = AgentCommandService::new(store.clone(), access, ports.clone());
    let mut events = agent_v2::AgentV2State::new(reads.clone(), commands.clone());
    if let Some((origin, buffered)) = review {
        events = events
            .with_single_fence_pages(buffered)
            .with_external_approval_review_origin(origin);
    }
    if let Some(source) = source {
        let updates = layer2_core::sandbox::DurableAgentUpdateRecorder::new(store.clone());
        updates.install_live_source(source);
        events = events
            .with_updates(updates)
            .with_event_wake(true, std::time::Duration::from_secs(1));
    }
    let operations = AgentOperationService::new(store.clone(), ports.clone());
    let context = AgentContextService::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        AgentService::new(
            store,
            profiles.clone(),
            ports,
            records::agent_capabilities(),
        ),
        profiles,
        Arc::new(defaults),
    );
    let origin = AgentPageOrigin::new("https://cma.example").unwrap();
    let mut responses_state =
        responses::v2::ResponsesV2State::new(origin.clone(), commands.clone(), reads.clone())
            .with_paged_events(true);
    if let Some(bindings) = bindings {
        responses_state = responses_state.with_bindings(bindings);
    }
    let replay = responses::v2::router(responses_state);
    let conversation_state =
        AgentConversationState::new(origin, reads.clone(), operations, context);
    agui::router(conversation_state.clone())
        .merge(responses::router(conversation_state))
        .merge(agent_v2::router(events))
        .merge(replay)
}

pub(crate) fn request(path: &str, last_event_id: Option<&str>) -> Request<Body> {
    let mut request = Request::get(path);
    if let Some(last_event_id) = last_event_id {
        request = request.header("last-event-id", last_event_id);
    }
    let mut request = request.body(Body::empty()).unwrap();
    let subject = SubjectId::new(records::OWNER);
    let authority = Authorization::new([Capability::UseOwnSandboxes]);
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(subject.clone()));
    request.extensions_mut().insert(authority.clone());
    request.extensions_mut().insert(CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), authority),
        actor: ResourceActor::Api {
            subject: subject.clone(),
            delegation_id: None,
        },
        credential: CredentialContext {
            issuer: "https://identity.example".into(),
            subject,
            credential_id: "event-replay-fixture".into(),
        },
        memberships: vec![],
    });
    request
}
