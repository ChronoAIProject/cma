use std::sync::{Arc, Mutex};

use cma_types::Authorization;
use layer2_core::profiles::{InMemoryProfileStore, ModelAccess, SandboxProfileContent};

use super::{
    access_tests::UnusedProvenance,
    resource_tests::{ResourceRead, ResourceReads},
    Caller, Capability, ConnectionBaselineLookup, ConnectionError, ConnectionLaunchFacts,
    ConnectionLaunchLookup, ConnectionTarget, ConnectionTargets, LaunchId, SandboxId, ServiceId,
    StoredConnectionTargets, SubjectId, TriggerId,
};

use crate::{AccessRequestReadError, ConnectionAccessRequestLookup, ConnectionServiceProfile};

pub(super) struct UnusedAccessRequests;

#[async_trait::async_trait]
impl ConnectionAccessRequestLookup for UnusedAccessRequests {
    async fn access_request_services(
        &self,
        _: &SubjectId,
        _: &str,
    ) -> Result<Vec<ServiceId>, AccessRequestReadError> {
        panic!("resource and launch targets do not read access requests")
    }
}

pub(super) struct EmptyBaseline;

#[async_trait::async_trait]
impl ConnectionBaselineLookup for EmptyBaseline {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        Ok(Vec::new())
    }
}

type LaunchResult = Result<Option<ConnectionLaunchFacts>, ConnectionError>;
type ProfileResult = Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError>;

#[derive(Default)]
pub(super) struct LaunchLookup {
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
    let resources = Arc::new(ResourceReads::new(launch.as_ref().and_then(|result| {
        let id = result.as_ref().ok()?.as_ref()?.sandbox.as_ref()?;
        Some(ResourceRead::Sandbox(id.clone(), Ok(None)))
    })));
    let source = StoredConnectionTargets {
        provenance: Arc::new(UnusedProvenance),
        access_requests: Arc::new(UnusedAccessRequests),
        resources: resources.clone(),
        sandbox_profiles: Arc::new(InMemoryProfileStore::default()),
        launches: Arc::new(LaunchLookup {
            launch: Mutex::new(launch),
            profile: Mutex::new(profile),
        }),
        baseline: Arc::new(EmptyBaseline),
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
            Some(Ok(Some(launch(Some(SandboxId("absent-sandbox".into())))))),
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
        Some(Ok(Some(Box::new(profile)))),
    )
    .await
    .unwrap();
    assert_eq!(
        selected,
        ["api-example", "cma:codex-subscription"].map(ServiceId::new)
    );
}
