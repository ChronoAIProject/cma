use std::sync::Arc;

use axum::{body::Body, http::Request, Router};
use cma_api_conversation::{agent_v2, agui};
use cma_api_rest::{agent_page::AgentPageOrigin, AgentConversationState, AuthenticatedSubject};
use layer2_core::{
    profiles::{
        store::InMemoryProfileStore, AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef,
    },
    resource_access::{
        CallerContext, CredentialContext, CredentialSource, MembershipError, OrganizationAuthority,
        OrganizationChoice, ResourceAccessService, ResourceActor,
    },
    sandbox::{
        agent_io::{
            AgentAuthorizationRevision, AgentCommandAdmissionAuthority, AgentCommandService,
            AgentOwner, CommandAuthorizationError,
        },
        store::{InMemorySandboxStore, SandboxStore, WorkspaceStore},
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

pub(crate) async fn router() -> Router {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let sandbox = records::sandbox("sbx_route", records::OWNER);
    let workspace = records::workspace("wks_route", "sbx_route", records::OWNER);
    let agent = records::seeded_agent("agt_fixture", AgentStatus::Ready, 2, None);
    let defaults = PlatformDefaults {
        sandbox_profile: SandboxProfileRef::new(sandbox.profile.id.clone(), 3),
        workspace_profile: WorkspaceProfileRef::new(workspace.profile.id.clone(), 2),
        agent_profile: AgentProfileRef::new(agent.profile.id.clone(), 1),
    };
    store.create_sandbox(sandbox).await.unwrap();
    store.create_workspace(workspace).await.unwrap();
    records::insert_agent(&store, agent, vec![]).await;
    let ports = Arc::new(ReadOnly);
    let access = Arc::new(ResourceAccessService::new(store.clone(), ports.clone()));
    let reads =
        AgentReadService::new(store.clone(), ports.clone()).with_resource_access(access.clone());
    let commands = AgentCommandService::new(store.clone(), access, ports.clone());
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
    agui::router(AgentConversationState::new(
        AgentPageOrigin::new("https://cma.example").unwrap(),
        reads.clone(),
        operations,
        context,
    ))
    .merge(agent_v2::router(agent_v2::AgentV2State::new(
        reads, commands,
    )))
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
