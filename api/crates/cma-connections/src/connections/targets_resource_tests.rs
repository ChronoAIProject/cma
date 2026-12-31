use std::{collections::VecDeque, sync::Mutex};

use cma_types::Authorization;
use layer2_core::profiles::{ModelAccess, SandboxProfileContent};

use super::*;

pub(in crate::connections) enum Read {
    Sandbox(Result<Option<ConnectionSandboxFacts>, ConnectionError>),
    Workspace(Result<Option<ConnectionWorkspaceFacts>, ConnectionError>),
    Agent(Result<Option<ConnectionAgentFacts>, ConnectionError>),
}

pub(in crate::connections) struct Lookup(Mutex<VecDeque<Read>>);

impl Lookup {
    pub(in crate::connections) fn new(reads: impl IntoIterator<Item = Read>) -> Self {
        Self(Mutex::new(reads.into_iter().collect()))
    }

    fn next(&self) -> Read {
        self.0.lock().unwrap().pop_front().expect("unexpected read")
    }

    pub(in crate::connections) fn assert_finished(&self) {
        assert!(self.0.lock().unwrap().is_empty(), "required read skipped");
    }
}

#[async_trait::async_trait]
impl ConnectionResourceLookup for Lookup {
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<ConnectionSandboxFacts>, ConnectionError> {
        assert_eq!(id.as_str(), "sandbox");
        match self.next() {
            Read::Sandbox(record) => record,
            _ => panic!("Sandbox read was out of order"),
        }
    }

    async fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<ConnectionWorkspaceFacts>, ConnectionError> {
        assert_eq!(id.as_str(), "workspace");
        match self.next() {
            Read::Workspace(record) => record,
            _ => panic!("Workspace read was out of order"),
        }
    }

    async fn agent(&self, id: &AgentId) -> Result<Option<ConnectionAgentFacts>, ConnectionError> {
        assert_eq!(id.as_str(), "agent");
        match self.next() {
            Read::Agent(record) => record,
            _ => panic!("Agent read was out of order"),
        }
    }
}

fn caller() -> Caller {
    Caller::new(SubjectId::new("requester"), Authorization::none())
}

fn profile() -> SandboxProfileContent {
    SandboxProfileContent {
        cpu_millis: 1000,
        memory_mib: 1024,
        runtime_image: None,
        service_scopes: vec![ServiceId::new("api-ungranted")],
        agent_provider: Default::default(),
        model_access: ModelAccess::OwnCredentials,
        max_workspaces: 1,
        max_agents_per_workspace: 1,
        workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(),
        environment_variables: Vec::new(),
    }
}

fn sandbox(owner: &str, status: SandboxStatus) -> ConnectionSandboxFacts {
    ConnectionSandboxFacts {
        owner: SubjectId::new(owner),
        status,
        profile: Box::new(profile()),
        grants: vec![ServiceId::new("api-granted")],
    }
}

#[tokio::test]
async fn sandbox_lookup_keeps_exact_owner_lifecycle_and_grants() {
    let id = SandboxId("sandbox".into());
    for (row, expected) in [
        (Ok(None), Err(ConnectionError::NotFound)),
        (
            Ok(Some(sandbox("foreign", SandboxStatus::Active))),
            Err(ConnectionError::NotFound),
        ),
        (
            Ok(Some(sandbox("requester", SandboxStatus::Retired))),
            Err(ConnectionError::NotFound),
        ),
        (
            Err(ConnectionError::Unavailable),
            Err(ConnectionError::Unavailable),
        ),
        (
            Ok(Some(sandbox("requester", SandboxStatus::Active))),
            Ok(vec![
                ServiceId::new("api-granted"),
                ServiceId::new("cma:codex-subscription"),
            ]),
        ),
    ] {
        let lookup = Lookup::new([Read::Sandbox(row)]);
        assert_eq!(sandbox_services(&lookup, &caller(), &id).await, expected);
        lookup.assert_finished();
    }
}

#[tokio::test]
async fn workspace_lookup_checks_owner_and_removal_before_parent_read() {
    let workspace = |owner, removed| ConnectionWorkspaceFacts {
        owner: SubjectId::new(owner),
        sandbox: SandboxId("sandbox".into()),
        removed,
    };
    let id = WorkspaceId("workspace".into());
    for record in [workspace("foreign", false), workspace("requester", true)] {
        let lookup = Lookup::new([Read::Workspace(Ok(Some(record)))]);
        assert_eq!(
            workspace_services(&lookup, &caller(), &id).await,
            Err(ConnectionError::NotFound)
        );
        lookup.assert_finished();
    }
    let lookup = Lookup::new([
        Read::Workspace(Ok(Some(workspace("requester", false)))),
        Read::Sandbox(Ok(None)),
    ]);
    assert_eq!(
        workspace_services(&lookup, &caller(), &id).await,
        Err(ConnectionError::NotFound)
    );
    lookup.assert_finished();
}

#[tokio::test]
async fn agent_lookup_checks_owner_and_lifecycle_before_parent_read() {
    let agent = |owner, status| ConnectionAgentFacts {
        owner: SubjectId::new(owner),
        sandbox: SandboxId("sandbox".into()),
        status,
    };
    let id = AgentId("agent".into());
    for record in [
        agent("foreign", AgentStatus::Stopped),
        agent("requester", AgentStatus::Deleted),
    ] {
        let lookup = Lookup::new([Read::Agent(Ok(Some(record)))]);
        assert_eq!(
            agent_services(&lookup, &caller(), &id).await,
            Err(ConnectionError::NotFound)
        );
        lookup.assert_finished();
    }
    let lookup = Lookup::new([
        Read::Agent(Ok(Some(agent("requester", AgentStatus::Stopped)))),
        Read::Sandbox(Ok(Some(sandbox("foreign", SandboxStatus::Active)))),
    ]);
    assert_eq!(
        agent_services(&lookup, &caller(), &id).await,
        Err(ConnectionError::NotFound)
    );
    lookup.assert_finished();
}

#[tokio::test]
async fn sandbox_lookup_preserves_grant_order_and_the_legacy_managed_service() {
    let id = SandboxId("sandbox".into());
    let mut row = sandbox("requester", SandboxStatus::Active);
    let mut content = profile();
    content.model_access = ModelAccess::ChronoaiManaged;
    content.service_scopes = ["api-ungranted", "api-priority"]
        .map(ServiceId::new)
        .to_vec();
    row.profile = Box::new(content);
    row.grants = ["api-extra", "api-priority", "api-extra", "chrono-llm"]
        .map(ServiceId::new)
        .to_vec();

    let lookup = Lookup::new([Read::Sandbox(Ok(Some(row)))]);
    assert_eq!(
        sandbox_services(&lookup, &caller(), &id).await.unwrap(),
        ["api-priority", "api-extra", "chrono-llm"].map(ServiceId::new)
    );
    lookup.assert_finished();
}
