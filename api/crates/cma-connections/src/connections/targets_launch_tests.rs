use std::sync::{Arc, Mutex};

use crate::connections::target_resources::tests::{Lookup, Read};
use cma_types::Authorization;
use layer2_core::{
    profiles::{InMemoryProfileStore, ModelAccess},
    sandbox::store::InMemorySandboxStore,
};

use super::{
    AgentAccessError, Caller, Capability, ConnectionError, ConnectionLaunchFacts,
    ConnectionLaunchLookup, ConnectionSandboxStore, ConnectionTarget, ConnectionTargets, LaunchId,
    SandboxId, SandboxProfileContent, ServiceId, StoredConnectionTargets, SubjectId, TriggerId,
};

#[async_trait::async_trait]
impl ConnectionSandboxStore for InMemorySandboxStore {
    async fn access_request_connection_services(
        &self,
        _: &SubjectId,
        _: &str,
    ) -> Result<Vec<ServiceId>, AgentAccessError> {
        panic!("launch targets do not read access requests")
    }
}

type LaunchResult = Result<Option<ConnectionLaunchFacts>, ConnectionError>;
type ProfileResult = Result<Option<SandboxProfileContent>, ConnectionError>;

pub(super) struct UnusedLaunchLookup;

#[async_trait::async_trait]
impl ConnectionLaunchLookup for UnusedLaunchLookup {
    async fn launch(&self, _: &LaunchId, _: &SubjectId) -> LaunchResult {
        panic!("profile targets do not read Launches")
    }

    async fn revision_profile(&self, _: &TriggerId, _: &str) -> ProfileResult {
        panic!("profile targets do not read Trigger revisions")
    }
}

struct LaunchLookup {
    launch: Mutex<Option<LaunchResult>>,
    profile: Mutex<Option<ProfileResult>>,
}

#[async_trait::async_trait]
impl ConnectionLaunchLookup for LaunchLookup {
    async fn launch(&self, id: &LaunchId, owner: &SubjectId) -> LaunchResult {
        assert_eq!(id.0, "requested-launch");
        assert_eq!(owner.as_str(), "requester");
        self.launch
            .lock()
            .unwrap()
            .take()
            .expect("unexpected Launch read")
    }

    async fn revision_profile(&self, trigger: &TriggerId, revision: &str) -> ProfileResult {
        assert_eq!(trigger.0, "saved-trigger");
        assert_eq!(revision, "saved-revision");
        self.profile
            .lock()
            .unwrap()
            .take()
            .expect("unexpected Trigger revision read")
    }
}

fn launch(sandbox: Option<SandboxId>) -> ConnectionLaunchFacts {
    ConnectionLaunchFacts {
        sandbox,
        trigger: TriggerId("saved-trigger".into()),
        revision: "saved-revision".into(),
    }
}

async fn services(
    capability: Capability,
    launch: Option<LaunchResult>,
    profile: Option<ProfileResult>,
) -> Result<Vec<ServiceId>, ConnectionError> {
    let resources = Arc::new(Lookup::new(
        launch
            .as_ref()
            .and_then(|row| row.as_ref().ok())
            .and_then(Option::as_ref)
            .and_then(|launch| launch.sandbox.as_ref())
            .map(|_| Read::Sandbox(Ok(None))),
    ));
    let launches = Arc::new(LaunchLookup {
        launch: Mutex::new(launch),
        profile: Mutex::new(profile),
    });
    let source = StoredConnectionTargets {
        resources: resources.clone(),
        sandbox_model: Arc::new(InMemorySandboxStore::default()),
        sandbox_profiles: Arc::new(InMemoryProfileStore::default()),
        launches: launches.clone(),
        baseline: Arc::new(super::profile_tests::PolicyReads::default()),
    };
    let caller = Caller {
        subject: SubjectId::new("requester"),
        authorization: Authorization::new([capability]),
    };
    let result = source
        .services(
            &caller,
            &ConnectionTarget::Launch {
                id: LaunchId("requested-launch".into()),
            },
        )
        .await;
    assert!(
        launches.launch.lock().unwrap().is_none(),
        "expected Launch read skipped"
    );
    assert!(
        launches.profile.lock().unwrap().is_none(),
        "expected Trigger revision read skipped"
    );
    resources.assert_finished();
    result
}

#[tokio::test]
async fn launch_target_refuses_before_reading_and_preserves_lookup_outcomes() {
    assert_eq!(
        services(Capability::ManageOwnProfiles, None, None).await,
        Err(ConnectionError::Forbidden)
    );
    let capability = Capability::LaunchTriggers;
    assert_eq!(
        services(capability, Some(Ok(None)), None).await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(
        services(capability, Some(Err(ConnectionError::Unavailable)), None).await,
        Err(ConnectionError::Unavailable)
    );
    assert_eq!(
        services(capability, Some(Ok(Some(launch(None)))), Some(Ok(None))).await,
        Err(ConnectionError::NotFound)
    );
    assert_eq!(
        services(
            capability,
            Some(Ok(Some(launch(None)))),
            Some(Err(ConnectionError::Unavailable)),
        )
        .await,
        Err(ConnectionError::Unavailable)
    );
}

#[tokio::test]
async fn launch_target_reads_exact_revision_only_when_sandbox_is_unresolved() {
    let capability = Capability::LaunchTriggers;
    assert_eq!(
        services(
            capability,
            Some(Ok(Some(launch(Some(SandboxId("sandbox".into())))))),
            None,
        )
        .await,
        Err(ConnectionError::NotFound)
    );
    let profile = SandboxProfileContent {
        cpu_millis: 1000,
        memory_mib: 1024,
        runtime_image: None,
        service_scopes: vec![ServiceId::new("api-example")],
        agent_provider: Default::default(),
        model_access: ModelAccess::OwnCredentials,
        max_workspaces: 1,
        max_agents_per_workspace: 1,
        workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(),
        environment_variables: Vec::new(),
    };
    let selected = services(
        capability,
        Some(Ok(Some(launch(None)))),
        Some(Ok(Some(profile))),
    )
    .await
    .unwrap();
    assert!(selected.contains(&ServiceId::new("api-example")));
    assert!(selected.contains(&ServiceId::new("cma:codex-subscription")));
}
