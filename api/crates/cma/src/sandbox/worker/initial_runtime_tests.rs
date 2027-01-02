use super::super::fenced_timeout::QuiescenceTarget;
use super::*;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::SandboxStatus;
use std::sync::Arc;

use layer2_core::ids::{SandboxId, SandboxProfileId, SubjectId};
use layer2_core::profiles::{
    content_digest, AgentProvider, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::store::InMemorySandboxStore;
use layer2_core::sandbox::{
    SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxPolicy, SandboxRuntimeImageOrigin,
    SandboxSignInState, SandboxWorkState,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::hosted::InMemoryHostedBackend;
use layer3_adapter::wire::v4::{BootstrapRuntimeReceipt, PublishedWorkspace};
use layer3_adapter::{
    PinnedReleasedRuntime, ReleasedLaneRevisions, ReleasedRuntime, ReleasedRuntimeImage,
    ReleasedRuntimeSource, RuntimeHandle,
};

use super::super::{
    ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorkerConfig,
    SandboxWorkerDependencies,
};
use crate::sandbox::credential::{
    CredentialError, CredentialMaterial, ManagedSandboxCredentials, SandboxCredentialController,
};
use crate::sandbox::live_agents::LiveAgentRegistry;
use crate::sandbox::runtime_mapping::sandbox_spec;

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

#[test]
fn cold_bootstrap_distinguishes_refusal_from_losing_authority_mid_call() {
    use futures_util::FutureExt;

    let attempt = || ColdBootstrapAttempt {
        attempt: 2,
        op_fence: 3,
        stage: "confirm_receiver",
    };
    let mut refused = attempt();
    drop(refused.authorized(std::future::pending::<()>()));
    assert!(matches!(refused.lost_receiver(), PhaseBError::CustodyLost));
    assert_eq!(refused.stage, "receiver_not_confirmed");

    let mut lost = attempt();
    assert!(lost
        .authorized(std::future::pending::<()>())
        .now_or_never()
        .is_none());
    assert!(matches!(lost.lost_receiver(), PhaseBError::CustodyLost));
    assert_eq!(lost.stage, "receiver_lost_during_call");
}

#[test]
fn cold_bootstrap_passes_only_the_original_supplied_key() {
    use layer2_core::sandbox::{binding::ProvidedCredential, SandboxCredentialSource};

    let mut sandbox = lifecycle_sandbox(None, None);
    let original = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
    let same_scope_key =
        ProvidedCredential::new("nyx_fixture_supplied_0000000000000002".into()).unwrap();
    sandbox.credential.source = SandboxCredentialSource::Provided {
        key_sha256: original.sha256(),
    };
    let material_for = |key| {
        ManagedSandboxCredentials::provided_material(&sandbox.id, &sandbox.owner, &[], key).unwrap()
    };
    let material = material_for(&original);
    let authority = material.authority.clone();
    let plan = bootstrap_credential(&sandbox, material.clone()).unwrap();
    assert_eq!(plan.value.expose(), original.expose());
    assert_eq!(plan.custody_generation, Some(1));
    assert_eq!(
        authority.provider_key_id,
        format!("provided-{}", original.sha256())
    );

    let mut mismatched = material;
    mismatched.value = material_for(&same_scope_key).value;
    assert!(bootstrap_credential(&sandbox, mismatched).is_err());
    assert!(bootstrap_credential(&sandbox, material_for(&same_scope_key)).is_err());

    sandbox.credential.source = SandboxCredentialSource::Binding {
        binding_id: "original-binding".into(),
        tool_endpoint: None,
    };
    let mut bound = material_for(&original);
    bound.source = sandbox.credential.source.clone();
    let plan = bootstrap_credential(&sandbox, bound.clone()).unwrap();
    assert_eq!(plan.value.expose(), original.expose());
    assert_eq!(plan.custody_generation, Some(1));
    let mut wrong_value = bound.clone();
    wrong_value.value = material_for(&same_scope_key).value;
    assert!(bootstrap_credential(&sandbox, wrong_value).is_err());
    bound.source = SandboxCredentialSource::Binding {
        binding_id: "different-binding".into(),
        tool_endpoint: None,
    };
    assert!(bootstrap_credential(&sandbox, bound).is_err());
}

#[test]
fn cold_bootstrap_managed_credential_checks_fingerprint_before_expiry() {
    use std::cell::Cell;
    use std::time::Duration;

    use layer2_core::sandbox::binding::ProvidedCredential;

    let sandbox = lifecycle_sandbox(None, None);
    let key = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
    let mut material =
        ManagedSandboxCredentials::provided_material(&sandbox.id, &sandbox.owner, &[], &key)
            .unwrap();
    material.source = sandbox.credential.source.clone();
    material.authority.grant_fingerprint =
        content_digest(&sandbox.credential.effective_reaches()).unwrap();
    let original_fingerprint = material.authority.grant_fingerprint.clone();
    let calls = Cell::new(0);
    let sample = || {
        calls.set(calls.get() + 1);
        SystemTime::UNIX_EPOCH + Duration::from_secs(100_000)
    };

    let exact_margin = sample() + crate::sandbox::worker::CREDENTIAL_EXPIRY_MARGIN;
    calls.set(0);
    material.authority.expires_at = layer2_core::rfc3339_at(exact_margin);
    assert!(matches!(
        bootstrap_credential_at(&sandbox, material.clone(), sample),
        Err(PhaseBError::CreateCredentialExpiry)
    ));
    assert_eq!(calls.get(), 1);

    material.authority.grant_fingerprint = "changed-fingerprint".into();
    assert!(matches!(
        bootstrap_credential_at(&sandbox, material.clone(), sample),
        Err(PhaseBError::Fatal)
    ));
    material.authority.grant_fingerprint = original_fingerprint;
    material.authority.expires_at = "malformed-expiry".into();
    assert!(matches!(
        bootstrap_credential_at(&sandbox, material.clone(), sample),
        Err(PhaseBError::Fatal)
    ));
    material.authority.expires_at = layer2_core::rfc3339_at(exact_margin + Duration::from_secs(1));
    let original = material.clone();
    let plan = bootstrap_credential_at(&sandbox, material, sample).unwrap();
    assert_eq!(plan.custody_generation, Some(1));
    assert_eq!(plan.value.expose(), key.expose());
    assert_eq!(calls.get(), 4);
    let pre_epoch = Cell::new(0);
    let plan = bootstrap_credential_at(&sandbox, original, || {
        pre_epoch.set(pre_epoch.get() + 1);
        SystemTime::UNIX_EPOCH
            .checked_sub(Duration::from_secs(1))
            .unwrap()
    })
    .unwrap();
    assert_eq!(plan.custody_generation, Some(1));
    assert_eq!(pre_epoch.get(), 1);
}

#[test]
fn cold_bootstrap_preserves_admitted_operation_across_takeover() {
    let mut sandbox = lifecycle_sandbox(None, None);
    sandbox.work.execution = Some(layer2_core::sandbox::ProvisioningExecution {
        command_timeout_seconds: 250,
        total_timeout_seconds: 350,
        clone_depth: 42,
    });
    sandbox.profile.content.software_install_commands = vec!["fixture-setup".into()];
    sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        runtime_id: "fixture-runtime".into(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(3),
        runtime_version: "fixture-image".into(),
        bound_at: sandbox.created_at.clone(),
    });
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        &sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-template".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "fixture-allocation".into(),
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    let mut ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "op_1".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-original".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str()),
            claim: None,
            controller: None,
        },
    };
    let workspace = WorkspacePlan {
        workspace_id: "ws_binding_reserved".into(),
        name: "workspace".into(),
        source: layer3_adapter::WorkspaceSource::Init,
        clone_depth: sandbox.work.execution.unwrap().clone_depth,
        repository_connection_id: None,
    };
    let credential = CredentialPlan {
        value: RuntimeCredential::new("fixture-material"),
        custody_generation: Some(1),
        github_route: None,
    };
    let first =
        cold_bootstrap_request(&sandbox, &ctx, credential.clone(), workspace.clone()).unwrap();
    ctx.lease = ctx
        .lease
        .take_over("fixture-successor".into(), 6_000)
        .unwrap();
    ctx.owner_epoch += 1;
    let second =
        cold_bootstrap_request(&sandbox, &ctx, credential.clone(), workspace.clone()).unwrap();
    assert_eq!(first.authority_fence, 1);
    assert_eq!(second.authority_fence, 2);
    assert_eq!(first.request, second.request);
    assert_eq!(first.provenance, second.provenance);
    assert_eq!(second.request.default_workspace, workspace);
    assert_eq!(second.request.install.commands, ["fixture-setup"]);
    assert_eq!(second.request.install.timeout_seconds, 250);
    assert_eq!(second.request.install.total_timeout_seconds, 350);
    assert_eq!(
        second.request.install.output_limit_bytes,
        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES
    );
    let provenance = second.provenance.as_ref().unwrap();
    assert_eq!(provenance.originating_fence, 1);
    assert_eq!(provenance.runtime.sandbox_id, sandbox.id.as_str());
    assert_eq!(provenance.runtime.generation, 3);
    assert_eq!(provenance.runtime.boot_id, "a".repeat(32));
    assert_eq!(
        provenance.runtime.home_identity,
        sandbox
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap()
    );

    let invalid_authority =
        AdapterError::Rejected("cold bootstrap requires exact create authority".into());
    let mut no_home = sandbox.clone();
    no_home.lifecycle.home = None;
    assert_eq!(
        cold_bootstrap_request(&no_home, &ctx, credential.clone(), workspace.clone()),
        Err(invalid_authority.clone())
    );
    let mut released = sandbox.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    assert_eq!(
        cold_bootstrap_request(&released, &ctx, credential.clone(), workspace.clone()),
        Err(invalid_authority.clone())
    );
    let mut unbound = sandbox.clone();
    unbound.lifecycle.home.as_mut().unwrap().receipt = None;
    assert_eq!(
        cold_bootstrap_request(&unbound, &ctx, credential.clone(), workspace.clone()),
        Err(invalid_authority.clone())
    );
    let mut corrupt = sandbox.clone();
    corrupt
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .receipt
        .as_mut()
        .unwrap()
        .volume_id = "foreign-volume".into();
    assert_eq!(
        cold_bootstrap_request(&corrupt, &ctx, credential.clone(), workspace.clone()),
        Err(invalid_authority.clone())
    );
    let mut invalid_execution = sandbox.clone();
    invalid_execution
        .work
        .execution
        .as_mut()
        .unwrap()
        .command_timeout_seconds = 601;
    assert_eq!(
        cold_bootstrap_request(
            &invalid_execution,
            &ctx,
            credential.clone(),
            workspace.clone()
        ),
        Err(invalid_authority)
    );

    let receipt = BootstrapRuntimeResponse::new(
        second.authority_fence,
        BootstrapRuntimeReceipt {
            rt_op_id: second.request.rt_op_id.clone(),
            default_workspace: PublishedWorkspace {
                workspace_id: workspace.workspace_id.clone(),
                name: workspace.name.clone(),
                path: "/home/cma/workspace".into(),
                resolved_commit: "b".repeat(40),
                source_commit: None,
            },
            install_commands: vec![layer3_adapter::CommandReceipt {
                index: 0,
                exit_code: 0,
                stdout_sha256: "c".repeat(64),
                stderr_sha256: "d".repeat(64),
            }],
        },
    );
    require_cold_bootstrap_receipt(&second, &receipt).unwrap();
    assert!(require_cold_bootstrap_receipt(&first, &receipt).is_err());
    let mut other_workspace = receipt.clone();
    other_workspace.receipt.default_workspace.workspace_id = "ws_other".into();
    assert!(require_cold_bootstrap_receipt(&second, &other_workspace).is_err());
    let mut wrong_path = receipt.clone();
    wrong_path.receipt.default_workspace.path = "/home/cma/other".into();
    assert!(require_cold_bootstrap_receipt(&second, &wrong_path).is_err());
    let mut wrong_commit = receipt.clone();
    wrong_commit.receipt.default_workspace.resolved_commit = "broken".into();
    assert!(require_cold_bootstrap_receipt(&second, &wrong_commit).is_err());
    let mut wrong_digest = receipt.clone();
    wrong_digest.receipt.install_commands[0].stdout_sha256 = "z".repeat(64);
    assert!(require_cold_bootstrap_receipt(&second, &wrong_digest).is_err());
    wrong_digest.receipt.install_commands[0].stdout_sha256 = "c".repeat(64);
    wrong_digest.receipt.install_commands[0].stderr_sha256 = "d".repeat(63);
    assert!(require_cold_bootstrap_receipt(&second, &wrong_digest).is_err());
    let pinned = "e".repeat(40);
    let mut snapshot = second.clone();
    snapshot.request.default_workspace.source = WorkspaceSource::RepositorySnapshot {
        url: "https://github.com/fixture/repository".into(),
        reference: Some(pinned.clone()),
    };
    let mut snapshot_receipt = receipt.clone();
    snapshot_receipt.receipt.default_workspace.source_commit = Some("f".repeat(40));
    assert!(matches!(
        require_cold_bootstrap_receipt(&snapshot, &snapshot_receipt),
        Err(AdapterError::Rejected(message))
            if message == "Bootstrap receipt does not prove the admitted Sandbox startup"
    ));
    let mut wrong_fence_and_pin = snapshot_receipt.clone();
    wrong_fence_and_pin.authority_fence = first.authority_fence;
    assert!(matches!(
        require_cold_bootstrap_receipt(&snapshot, &wrong_fence_and_pin),
        Err(AdapterError::Rejected(message))
            if message == "runtime bootstrap receipt does not match the admitted operation"
    ));
    snapshot_receipt.receipt.default_workspace.source_commit = Some(pinned);
    require_cold_bootstrap_receipt(&snapshot, &snapshot_receipt).unwrap();
    let mut incomplete = receipt;
    incomplete.receipt.install_commands[0].exit_code = 1;
    assert!(require_cold_bootstrap_receipt(&second, &incomplete).is_err());

    let mut wrong_scope = ctx.clone();
    wrong_scope.sandbox_id = SandboxId("sbx_other".into());
    assert!(cold_bootstrap_request(
        &sandbox,
        &wrong_scope,
        credential.clone(),
        workspace.clone()
    )
    .is_err());
    wrong_scope.sandbox_id = sandbox.id.clone();
    wrong_scope.runtime_generation += 1;
    assert!(cold_bootstrap_request(
        &sandbox,
        &wrong_scope,
        credential.clone(),
        workspace.clone()
    )
    .is_err());
    let mut wrong_depth = workspace.clone();
    wrong_depth.clone_depth += 1;
    assert!(cold_bootstrap_request(&sandbox, &ctx, credential.clone(), wrong_depth).is_err());
    sandbox
        .work
        .execution
        .as_mut()
        .unwrap()
        .total_timeout_seconds = 249;
    assert!(cold_bootstrap_request(&sandbox, &ctx, credential.clone(), workspace.clone()).is_err());
    sandbox
        .work
        .execution
        .as_mut()
        .unwrap()
        .total_timeout_seconds = 350;
    sandbox.runtime.as_mut().unwrap().boot_id = None;
    assert!(cold_bootstrap_request(&sandbox, &ctx, credential, workspace).is_err());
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
        service_scopes: vec![],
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
        work: SandboxWorkState::settled("2026-09-05T00:00:00Z".into()),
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
fn trigger_machine_routes_the_qualified_release_without_mutating_the_profile() {
    let image = format!("registry.example/omarchy@sha256:{}", "a".repeat(64));
    let mut sandbox = lifecycle_sandbox(None, None);
    sandbox.origin = SandboxOrigin::Trigger {
        launch_id: "lnc_machine".into(),
    };
    let original = sandbox.profile.clone();
    assert!(managed_desktop_creation_release(&sandbox).is_none());
    sandbox.lifecycle.trigger_machine_image = Some(image.clone());
    assert!(sandbox.validate().is_err());
    sandbox.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
    sandbox.validate().unwrap();
    let release = managed_desktop_creation_release(&sandbox).unwrap();
    assert_eq!(release.machine.as_deref(), Some(image.as_str()));
    assert!(release.agent.is_empty());
    let spec = crate::sandbox::sandbox_spec(&sandbox, "test").unwrap();
    assert_eq!(spec.runtime_image, Some(image));
    assert_eq!(spec.environment["CMA_MACHINE_INCLUDED"], "1");
    assert_eq!(sandbox.profile, original);
    sandbox.origin = SandboxOrigin::Manual;
    assert!(sandbox.validate().is_err());
    assert!(sandbox.trigger_machine_image().is_none());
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
    let InitialRuntimeSelection {
        released, version, ..
    } = worker
        .initial_runtime_release(&sandbox, &legacy_spec, 1, InitialRuntimePurpose::Provision)
        .await
        .unwrap();
    assert_eq!(released, Some(admitted.clone()));
    assert_eq!(version, qualified);

    // Native-pooled first allocation (spec.runtime_image == Some(qualified)) keeps `qualified`.
    let mut pooled_spec = legacy_spec;
    pooled_spec.runtime_image = Some(qualified.clone());
    let InitialRuntimeSelection {
        released, version, ..
    } = worker
        .initial_runtime_release(&sandbox, &pooled_spec, 1, InitialRuntimePurpose::Provision)
        .await
        .unwrap();
    assert_eq!(released, Some(admitted.clone()));
    assert_eq!(version, qualified);

    pooled_spec.runtime_image = Some(String::new());
    let empty_image = worker
        .initial_runtime_release(
            &sandbox,
            &pooled_spec,
            1,
            InitialRuntimePurpose::HomeReservation,
        )
        .await
        .unwrap();
    assert_eq!(empty_image.released, Some(admitted));
    assert_eq!(empty_image.version, qualified);
    assert!(!empty_image.requires_current_release);

    // Plain Sandbox without admitted repository digest follows the advanced release.
    let mut plain = lifecycle_sandbox(None, None);
    plain.id = SandboxId("sbx_plain_latest".into());
    let pinned_worker = test_worker(
        store,
        &advanced,
        Arc::new(PinnedReleasedRuntime::new(advanced.clone(), None)),
    );
    let plain_spec = sandbox_spec(&plain, "test").unwrap();
    let plain_selection = pinned_worker
        .initial_runtime_release(&plain, &plain_spec, 1, InitialRuntimePurpose::Provision)
        .await
        .unwrap();
    assert_eq!(plain_selection.version, advanced);
    let home_selection = pinned_worker
        .initial_runtime_release(
            &plain,
            &plain_spec,
            1,
            InitialRuntimePurpose::HomeReservation,
        )
        .await
        .unwrap();
    assert_eq!(home_selection.version, advanced);
    assert!(home_selection.requires_current_release);
}
