use super::*;
use layer2_core::sandbox::SandboxStatus;
use std::sync::Arc;

use layer2_core::ids::{SandboxId, SandboxProfileId, SubjectId};
use layer2_core::profiles::{
    content_digest, AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::store::InMemorySandboxStore;
use layer2_core::sandbox::{
    AgentOperationService, DurableAgentUpdateRecorder, SandboxCredentialState, SandboxLimits,
    SandboxOrigin, SandboxPolicy, SandboxRuntimeImageOrigin, SandboxSignInState, SandboxWorkState,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::{
    PinnedReleasedRuntime, ReleasedLaneRevisions, ReleasedRuntime, ReleasedRuntimeSource,
};

use super::super::{
    ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorkerConfig,
    SandboxWorkerDependencies,
};
use crate::sandbox::credential::{
    CredentialError, CredentialMaterial, SandboxCredentialController,
};
use crate::sandbox::live_agents::LiveAgentRegistry;

impl SandboxWorker {
    pub(in crate::sandbox) async fn publish_provisioned_fixture(
        &self,
        store: &crate::store::MongoSandboxStore,
        claimed: &Sandbox,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        use layer2_core::sandbox::store::{ClaimedWork, SandboxWorkerStore, WorkAuthority};
        use layer2_core::sandbox::{RuntimeBinding, SandboxWorkStep};
        let authority = WorkAuthority::new(
            ClaimedWork::Sandbox(Box::new(claimed.clone())),
            tokio::time::Instant::now(),
        );
        authority
            .run(
                async {
                    let spec = crate::sandbox::runtime_mapping::sandbox_spec(claimed, "test")
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    let target = layer3_adapter::RuntimeProvisionRequest::new(1, spec);
                    let adapter = &self.dependencies.adapter;
                    let handle = adapter
                        .provision_runtime(&target)
                        .await
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                    let status = crate::sandbox::runtime_attachment::provisioned_runtime_status(
                        adapter.as_ref(),
                        &target.spec,
                        &handle,
                        target.generation,
                    )
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                    let binding = RuntimeBinding {
                        boot_id: status.map(|status| status.boot_id),
                        provision_generation: Some(1),
                        runtime_id: handle.0,
                        runtime_version: self.config.runtime_version.clone(),
                        bound_at: layer2_core::rfc3339_at(now),
                    };
                    self.publish_runtime_binding(
                        claimed.clone(),
                        binding,
                        SandboxWorkStep::RunInstall,
                        now,
                    )
                    .await?;
                    Ok(true)
                },
                || async {
                    let at = layer2_core::now_rfc3339();
                    let deadline = layer2_core::rfc3339_at(
                        SystemTime::now()
                            + std::time::Duration::from_secs(
                                layer2_core::sandbox::store::WORK_LEASE_SECONDS,
                            ),
                    );
                    store.renew_sandbox_authority(claimed, &at, &deadline).await
                },
            )
            .await
    }
}

struct NoopCreds;
#[async_trait::async_trait]
impl SandboxCredentialController for NoopCreds {
    async fn issue(
        &self,
        _: &Sandbox,
        _: u64,
        _: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        unreachable!()
    }
    async fn material(
        &self,
        _: &SandboxId,
        _: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        unreachable!()
    }
    async fn custodied(&self, _: &SandboxId) -> Result<Vec<CredentialMaterial>, CredentialError> {
        unreachable!()
    }
    async fn forget(&self, _: &SandboxId, _: u64) -> Result<(), CredentialError> {
        unreachable!()
    }
    async fn revoke(&self, _: &Sandbox, _: &str) -> Result<(), CredentialError> {
        unreachable!()
    }
}

struct NoopWorkspaces;
#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for NoopWorkspaces {
    async fn create_profile_workspace(
        &self,
        _: &Sandbox,
        _: &RuntimeHandle,
        _: &layer2_core::profiles::WorkspaceProfileRef,
        _: u16,
        _: &str,
    ) -> Result<(), SandboxDependencyError> {
        unreachable!()
    }
}

#[derive(Debug)]
struct LaneSource(ReleasedRuntime);
impl ReleasedRuntimeSource for LaneSource {
    fn snapshot(&self) -> ReleasedRuntime {
        self.0.clone()
    }
    fn require_current(
        &self,
        released: &ReleasedRuntime,
    ) -> Result<(), layer3_adapter::StaleReleasedRuntime> {
        if *released == self.0 {
            Ok(())
        } else {
            Err(layer3_adapter::StaleReleasedRuntime)
        }
    }
}

fn test_worker(
    store: Arc<InMemorySandboxStore>,
    default_version: &str,
    source: Arc<dyn ReleasedRuntimeSource>,
) -> Arc<SandboxWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    let adapter = Arc::new(CodexAdapter::with_backend(
        InMemoryHostedBackend::default(),
        CodexSandboxSpec::default(),
    ));
    let deps = SandboxWorkerDependencies {
        store: store.clone(),
        adapter,
        credentials: Arc::new(NoopCreds),
        workspaces: Arc::new(NoopWorkspaces),
        registry: registry.clone(),
        updates: DurableAgentUpdateRecorder::new(store.clone()),
        operations: AgentOperationService::new(store, registry),
    };
    SandboxWorker::new(
        deps,
        SandboxWorkerConfig::new("worker", "test", default_version, SandboxPolicy::default())
            .with_released_runtime(source),
    )
}

fn lifecycle_sandbox(image: Option<&str>, origin: Option<SandboxRuntimeImageOrigin>) -> Sandbox {
    let content = SandboxProfileContent {
        runtime_image: image.map(str::to_owned),
        cpu_millis: 1_000,
        memory_mib: 2_048,
        nyxid_services: vec![],
        agent_provider: AgentProvider::Codex,
        model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 4,
        max_agents_per_workspace: 4,
        workspace_profiles: vec![],
        software_install_commands: vec![],
        environment_variables: vec![],
    };
    let mut sandbox = Sandbox {
        id: SandboxId("sbx_initial_runtime".into()),
        owner: SubjectId("owner".into()),
        name: "initial-runtime".into(),
        origin: SandboxOrigin::Lifecycle {
            operation_id: "op_1".into(),
        },
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_1".into()),
            revision: 1,
            digest: content_digest(&content).unwrap(),
            always_on: None,
            content,
        },
        status: SandboxStatus::Provisioning,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            reaches: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        work: SandboxWorkState::new(
            SandboxWorkStep::ProvisionRuntime,
            "2026-09-05T00:00:00Z".into(),
        ),
        revision: 1,
        created_at: "2026-09-05T00:00:00Z".into(),
        updated_at: "2026-09-05T00:00:00Z".into(),
        last_activity_at: "2026-09-05T00:00:00Z".into(),
        retired_at: None,
        purge_after: None,
    };
    sandbox.lifecycle.runtime_image_origin = origin;
    sandbox.validate().unwrap();
    sandbox
}

#[test]
fn managed_creation_release_populates_the_lane_matching_image_origin() {
    let desktop_image = format!("registry.example/agent@sha256:{}", "a".repeat(64));
    let machine_image = format!("registry.example/omarchy@sha256:{}", "b".repeat(64));

    let desktop = managed_desktop_creation_release(&lifecycle_sandbox(
        Some(&desktop_image),
        Some(SandboxRuntimeImageOrigin::ManagedDesktop),
    ))
    .expect("managed desktop creation release");
    assert_eq!(desktop.agent, desktop_image);
    assert_eq!(desktop.machine, None);
    assert!(desktop.image(&desktop_image).is_some());
    assert!(desktop.image(&machine_image).is_none());

    let machine = managed_desktop_creation_release(&lifecycle_sandbox(
        Some(&machine_image),
        Some(SandboxRuntimeImageOrigin::ManagedMachine),
    ))
    .expect("managed machine creation release");
    assert!(machine.agent.is_empty());
    assert_eq!(machine.machine.as_deref(), Some(machine_image.as_str()));
    assert!(machine.image(&machine_image).is_some());
    assert!(machine.image(&desktop_image).is_none());

    assert_eq!(
        managed_desktop_creation_release(&lifecycle_sandbox(
            Some(&machine_image),
            Some(SandboxRuntimeImageOrigin::UserSelected),
        )),
        None
    );
    assert_eq!(
        managed_desktop_creation_release(&lifecycle_sandbox(None, None)),
        None
    );
}

#[tokio::test]
async fn initial_runtime_release_preserves_admitted_agent_digest_after_release_advances() {
    let qualified = format!("registry.example/agent@sha256:{}", "a".repeat(64));
    let advanced = format!("registry.example/agent@sha256:{}", "b".repeat(64));
    let store = Arc::new(InMemorySandboxStore::default());
    let worker = test_worker(
        store.clone(),
        &advanced,
        Arc::new(LaneSource(ReleasedRuntime {
            revision: 2,
            agent: advanced.clone(),
            machine: None,
            lane_revisions: Some(ReleasedLaneRevisions {
                agent: 2,
                machine: None,
            }),
        })),
    );

    let sandbox = lifecycle_sandbox(None, None);
    assert_eq!(sandbox.managed_runtime_lane(), Some(ReleasedLane::Agent));
    let admitted = ReleasedRuntime {
        revision: 0,
        agent: qualified.clone(),
        machine: None,
        lane_revisions: None,
    };
    store.set_admitted_runtime_release(sandbox.id.clone(), admitted.clone());

    // Legacy/non-native first allocation (spec.runtime_image == None) keeps `qualified`.
    let legacy_spec = sandbox_spec(&sandbox, "test").unwrap();
    assert_eq!(legacy_spec.runtime_image, None);
    let (released, version) = worker
        .initial_runtime_release(&sandbox, &legacy_spec, 1)
        .await
        .unwrap();
    assert_eq!(released, Some(admitted.clone()));
    assert_eq!(version, qualified);

    // Native-pooled first allocation (spec.runtime_image == Some(qualified)) keeps `qualified`.
    let mut pooled_spec = legacy_spec;
    pooled_spec.runtime_image = Some(qualified.clone());
    let (released, version) = worker
        .initial_runtime_release(&sandbox, &pooled_spec, 1)
        .await
        .unwrap();
    assert_eq!(released, Some(admitted));
    assert_eq!(version, qualified);

    // Plain Sandbox without admitted repository digest follows the advanced release.
    let mut plain = lifecycle_sandbox(None, None);
    plain.id = SandboxId("sbx_plain_latest".into());
    let pinned_worker = test_worker(
        store,
        &advanced,
        Arc::new(PinnedReleasedRuntime::new(advanced.clone(), None)),
    );
    let plain_spec = sandbox_spec(&plain, "test").unwrap();
    let (_, plain_version) = pinned_worker
        .initial_runtime_release(&plain, &plain_spec, 1)
        .await
        .unwrap();
    assert_eq!(plain_version, advanced);
}
