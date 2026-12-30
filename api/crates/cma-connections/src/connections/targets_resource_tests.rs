use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use cma_types::Authorization;
use layer2_core::{
    profiles::{InMemoryProfileStore, ModelAccess},
    sandbox::{store::InMemorySandboxStore, SandboxPolicy},
};

use super::{
    launch_tests::LaunchLookup, AgentId, AgentStatus, Caller, Capability, ConnectionError,
    ConnectionTarget, ConnectionTargets, SandboxId, SandboxProfileContent, SandboxStatus,
    ServiceId, StoredConnectionTargets, SubjectId, WorkspaceId,
};
use crate::{
    ConnectionAgentFacts, ConnectionResourceLookup, ConnectionSandboxFacts,
    ConnectionWorkspaceFacts,
};

pub(super) enum ResourceRead {
    Sandbox(
        SandboxId,
        Result<Option<ConnectionSandboxFacts>, ConnectionError>,
    ),
    Workspace(
        WorkspaceId,
        Result<Option<ConnectionWorkspaceFacts>, ConnectionError>,
    ),
    Agent(
        AgentId,
        Result<Option<ConnectionAgentFacts>, ConnectionError>,
    ),
}

pub(super) struct ResourceReads(Mutex<VecDeque<ResourceRead>>);

impl ResourceReads {
    pub(super) fn new(expected: impl IntoIterator<Item = ResourceRead>) -> Self {
        Self(Mutex::new(expected.into_iter().collect()))
    }

    fn next(&self) -> Option<ResourceRead> {
        self.0.lock().unwrap().pop_front()
    }

    pub(super) fn assert_finished(&self) {
        assert!(self.next().is_none(), "a resource read was skipped");
    }
}

#[async_trait::async_trait]
impl ConnectionResourceLookup for ResourceReads {
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<ConnectionSandboxFacts>, ConnectionError> {
        let Some(ResourceRead::Sandbox(expected, result)) = self.next() else {
            panic!("unexpected Sandbox read: {id:?}");
        };
        assert_eq!(&expected, id);
        result
    }

    async fn workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<ConnectionWorkspaceFacts>, ConnectionError> {
        let Some(ResourceRead::Workspace(expected, result)) = self.next() else {
            panic!("unexpected Workspace read: {id:?}");
        };
        assert_eq!(&expected, id);
        result
    }

    async fn agent(&self, id: &AgentId) -> Result<Option<ConnectionAgentFacts>, ConnectionError> {
        let Some(ResourceRead::Agent(expected, result)) = self.next() else {
            panic!("unexpected Agent read: {id:?}");
        };
        assert_eq!(&expected, id);
        result
    }
}

fn sandbox(owner: &str, status: SandboxStatus) -> ConnectionSandboxFacts {
    ConnectionSandboxFacts {
        owner: SubjectId::new(owner),
        status,
        profile: SandboxProfileContent {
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
        },
        grants: vec![ServiceId::new("api-granted")],
    }
}

async fn services(
    target: &ConnectionTarget,
    capability: Capability,
    expected: impl IntoIterator<Item = ResourceRead>,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let resources = Arc::new(ResourceReads::new(expected));
    let source = StoredConnectionTargets {
        sandbox_model: Arc::new(InMemorySandboxStore::default()),
        resources: resources.clone(),
        sandbox_profiles: Arc::new(InMemoryProfileStore::default()),
        launches: Arc::new(LaunchLookup::default()),
        policy: Arc::new(SandboxPolicy::default()),
    };
    let caller = Caller {
        subject: SubjectId::new("requester"),
        authorization: Authorization::new([capability]),
    };
    let result = source.services(&caller, target).await;
    resources.assert_finished();
    result
}

#[tokio::test]
async fn workspace_target_checks_capability_owner_and_removal_before_the_sandbox() {
    let id = WorkspaceId("workspace".into());
    let sandbox_id = SandboxId("workspace-sandbox".into());
    let target = ConnectionTarget::Workspace { id: id.clone() };
    assert_eq!(
        services(&target, Capability::ManageOwnProfiles, []).await,
        Err(ConnectionError::Forbidden)
    );
    for (owner, removed) in [("foreign", false), ("requester", true)] {
        let workspace = ConnectionWorkspaceFacts {
            owner: SubjectId::new(owner),
            sandbox: sandbox_id.clone(),
            removed,
        };
        assert_eq!(
            services(
                &target,
                Capability::UseOwnSandboxes,
                [ResourceRead::Workspace(id.clone(), Ok(Some(workspace)))],
            )
            .await,
            Err(ConnectionError::NotFound)
        );
    }
    let workspace = ConnectionWorkspaceFacts {
        owner: SubjectId::new("requester"),
        sandbox: sandbox_id.clone(),
        removed: false,
    };
    assert_eq!(
        services(
            &target,
            Capability::UseOwnSandboxes,
            [
                ResourceRead::Workspace(id, Ok(Some(workspace))),
                ResourceRead::Sandbox(sandbox_id, Ok(None)),
            ],
        )
        .await,
        Err(ConnectionError::NotFound)
    );
}

#[tokio::test]
async fn agent_target_refuses_deleted_agents_and_checks_the_bound_sandbox_owner() {
    let id = AgentId("agent".into());
    let sandbox_id = SandboxId("agent-sandbox".into());
    let target = ConnectionTarget::Agent { id: id.clone() };
    let agent = |owner, status| ConnectionAgentFacts {
        owner: SubjectId::new(owner),
        sandbox: sandbox_id.clone(),
        status,
    };
    for (owner, status) in [
        ("foreign", AgentStatus::Stopped),
        ("requester", AgentStatus::Deleted),
    ] {
        assert_eq!(
            services(
                &target,
                Capability::UseOwnSandboxes,
                [ResourceRead::Agent(
                    id.clone(),
                    Ok(Some(agent(owner, status)))
                )],
            )
            .await,
            Err(ConnectionError::NotFound)
        );
    }
    assert_eq!(
        services(
            &target,
            Capability::UseOwnSandboxes,
            [
                ResourceRead::Agent(
                    id.clone(),
                    Ok(Some(agent("requester", AgentStatus::Stopped)))
                ),
                ResourceRead::Sandbox(
                    sandbox_id.clone(),
                    Ok(Some(sandbox("foreign", SandboxStatus::Active))),
                ),
            ],
        )
        .await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(
        services(
            &target,
            Capability::UseOwnSandboxes,
            [
                ResourceRead::Agent(id, Ok(Some(agent("requester", AgentStatus::Stopped)))),
                ResourceRead::Sandbox(
                    sandbox_id.clone(),
                    Ok(Some(sandbox("requester", SandboxStatus::Active))),
                ),
            ],
        )
        .await,
        Ok(vec![
            ServiceId::new("api-granted"),
            ServiceId::new("cma:codex-subscription"),
        ])
    );
}

#[tokio::test]
async fn sandbox_target_preserves_missing_retired_and_unavailable_outcomes() {
    let id = SandboxId("sandbox".into());
    let target = ConnectionTarget::Sandbox { id: id.clone() };
    for (row, expected) in [
        (Ok(None), ConnectionError::NotFound),
        (
            Ok(Some(sandbox("requester", SandboxStatus::Retired))),
            ConnectionError::NotFound,
        ),
        (
            Err(ConnectionError::Unavailable),
            ConnectionError::Unavailable,
        ),
    ] {
        assert_eq!(
            services(
                &target,
                Capability::UseOwnSandboxes,
                [ResourceRead::Sandbox(id.clone(), row)],
            )
            .await,
            Err(expected)
        );
    }
}
