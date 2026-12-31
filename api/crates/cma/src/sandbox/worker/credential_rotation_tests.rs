use super::*;
use layer2_core::sandbox::SandboxHome;
use layer2_core::SandboxId;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    HomeVolumeStore, RuntimeProvisionRequest, SandboxAdapter, SandboxSpec, WorkspaceSource,
};

/// The exact retained Home of an Active Sandbox; nothing allocates or removes it.
struct BoundHome(HomeVolumeAttachment);

#[async_trait::async_trait]
impl HomeVolumeStore for BoundHome {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }
    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        Err(AdapterError::Unsupported(
            "the Home is already bound".into(),
        ))
    }
    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }
    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        Err(AdapterError::Unsupported(
            "credential rotation keeps the Home".into(),
        ))
    }
}

fn bound_home(sandbox: &SandboxId) -> HomeVolumeAttachment {
    let mut home = SandboxHome::reserve(
        sandbox,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "generation-one".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-pvc".into(),
        storage_generation: "original-disk".into(),
    })
    .unwrap();
    home.attachment().unwrap()
}

fn credential(generation: u64) -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new(format!("fixture-credential-{generation}").as_str()),
        custody_generation: Some(generation),
        github_route: None,
    }
}

#[tokio::test]
async fn consecutive_active_rotations_do_not_fence_runtime_operations() {
    let id = SandboxId::generate();
    let sandbox = id.as_str();
    let home = bound_home(&id);
    let adapter = CodexAdapter::in_memory(CodexSandboxSpec::default())
        .0
        .with_home_volumes(Arc::new(BoundHome(home.clone())));
    let handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(
            1,
            SandboxSpec {
                sandbox_id: sandbox.into(),
                home_volume: Some(Box::new(home)),
                ..SandboxSpec::default()
            },
        ))
        .await
        .unwrap();
    let status = adapter.runtime_status(&handle).await.unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: status.sandbox_id,
        generation: status.generation,
        home_identity: status.home_identity,
        boot_id: status.boot_id,
    };
    // The first admitted major operation runs at op fence 1.
    let bootstrap = |fence| {
        BootstrapRuntimeRequest::new_v4(
            fence,
            BootstrapRuntimePayload {
                rt_op_id: DeterministicKeyTree::new(sandbox, "fixture-bootstrap", 1)
                    .supervisor_operation_key("bootstrap_runtime")
                    .to_string(),
                credential: credential(1),
                install: CommandPlan {
                    commands: Vec::new(),
                    timeout_seconds: 10,
                    total_timeout_seconds: 10,
                    output_limit_bytes: 1024,
                },
                default_workspace: WorkspacePlan {
                    workspace_id: "credential-rotation-workspace".into(),
                    name: "main".into(),
                    source: WorkspaceSource::Init,
                    clone_depth: 1,
                    repository_connection_id: None,
                },
            },
            MutationProvenance {
                originating_fence: 1,
                runtime: runtime.clone(),
                workspace_id: None,
            },
        )
    };
    let bootstrapped = adapter
        .bootstrap_runtime(&handle, &bootstrap(1))
        .await
        .unwrap();

    // Hot service-access revisions and periodic rotations do not advance the
    // op fence; each one still settles as its own credential generation.
    for generation in [2, 3] {
        let request =
            active_rotation_request(sandbox, generation, runtime.clone(), credential(generation))
                .unwrap();
        assert_eq!(request.authority_fence, generation);
        assert_eq!(
            request.provenance.as_ref().unwrap().originating_fence,
            generation
        );
        let receipt = adapter.rotate_credential(&handle, &request).await.unwrap();
        assert_eq!(receipt.authority_fence, generation);
        assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
        assert!(receipt.receipt.installed);
    }

    // A later Runtime-scoped major operation at op fence 2 is not stale.
    let replayed = adapter
        .bootstrap_runtime(&handle, &bootstrap(2))
        .await
        .unwrap();
    assert_eq!(replayed.authority_fence, 2);
    assert_eq!(replayed.receipt, bootstrapped.receipt);

    assert!(matches!(
        active_rotation_request(sandbox, 0, runtime, credential(0)),
        Err(SandboxStoreError::Conflict)
    ));
}

/// A provisioned and bootstrapped in-memory runtime of one Active Sandbox.
pub(in crate::sandbox) struct BootstrappedRuntime {
    pub(in crate::sandbox) adapter: CodexAdapter,
    pub(in crate::sandbox) backend: layer3_adapter::hosted::InMemoryHostedBackend,
    pub(in crate::sandbox) handle: RuntimeHandle,
    pub(in crate::sandbox) runtime: RuntimeIdentity,
}

pub(in crate::sandbox) async fn bootstrapped_runtime() -> BootstrappedRuntime {
    let id = SandboxId::generate();
    let home = bound_home(&id);
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = adapter.with_home_volumes(Arc::new(BoundHome(home.clone())));
    let handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(
            1,
            SandboxSpec {
                sandbox_id: id.as_str().into(),
                home_volume: Some(Box::new(home)),
                ..SandboxSpec::default()
            },
        ))
        .await
        .unwrap();
    let status = adapter.runtime_status(&handle).await.unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: status.sandbox_id,
        generation: status.generation,
        home_identity: status.home_identity,
        boot_id: status.boot_id,
    };
    let bootstrap = BootstrapRuntimeRequest::new_v4(
        1,
        BootstrapRuntimePayload {
            rt_op_id: DeterministicKeyTree::new(id.as_str(), "fixture-bootstrap", 1)
                .supervisor_operation_key("bootstrap_runtime")
                .to_string(),
            credential: credential(1),
            install: CommandPlan {
                commands: Vec::new(),
                timeout_seconds: 10,
                total_timeout_seconds: 10,
                output_limit_bytes: 1024,
            },
            default_workspace: WorkspacePlan {
                workspace_id: "owner-header-workspace".into(),
                name: "main".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
        MutationProvenance {
            originating_fence: 1,
            runtime: runtime.clone(),
            workspace_id: None,
        },
    );
    adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    BootstrappedRuntime {
        adapter,
        backend,
        handle,
        runtime,
    }
}

/// The receiver an Active custody confirmation returns for `fixture`.
pub(in crate::sandbox) fn acknowledged_receiver(
    fixture: &BootstrappedRuntime,
    valid_for: Duration,
) -> ConfirmedSandboxReceiver {
    use layer3_adapter::owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
    };
    ConfirmedSandboxReceiver {
        handle: fixture.handle.clone(),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: fixture.runtime.clone(),
                instance_id: "fixture-member".into(),
                epoch: 3,
            },
        },
        valid_until: tokio::time::Instant::now() + valid_for,
    }
}

/// The Sandbox owner each `action` sent to the runtime presented, in order.
pub(in crate::sandbox) fn sent_owners(
    backend: &layer3_adapter::hosted::InMemoryHostedBackend,
    action: &str,
) -> Vec<Option<layer3_adapter::owner_protocol::SandboxTransportOwner>> {
    backend
        .sandbox_mutations()
        .into_iter()
        .filter(|(sent, _)| *sent == action)
        .map(|(_, owner)| owner)
        .collect()
}

#[tokio::test]
async fn active_rotation_presents_the_acknowledged_sandbox_owner() {
    let fixture = bootstrapped_runtime().await;
    let request = active_rotation_request(
        &fixture.runtime.sandbox_id,
        2,
        fixture.runtime.clone(),
        credential(2),
    )
    .unwrap();
    let receiver = acknowledged_receiver(&fixture, Duration::from_secs(5));
    let receipt = rotate_as_sandbox_owner(&fixture.adapter, &fixture.handle, &request, &receiver)
        .await
        .expect("a live acknowledgement sends the rotation")
        .unwrap();
    assert!(receipt.receipt.installed);
    let sent = (request.authority_fence, request.request.rt_op_id.as_str());
    assert!(credential_rotation_receipt(
        sent,
        (receipt.authority_fence, &receipt.receipt.rt_op_id),
        receipt.receipt.installed,
    ));
    assert!(!credential_rotation_receipt(
        sent,
        (receipt.authority_fence, "foreign-operation"),
        receipt.receipt.installed,
    ));
    // The transport presents exactly this owner as the Sandbox owner header.
    assert_eq!(
        sent_owners(&fixture.backend, "rotate_credential"),
        vec![Some(receiver.acknowledgement.owner.clone())]
    );
}

#[tokio::test]
async fn active_rotation_without_live_custody_of_its_receiver_sends_nothing() {
    let fixture = bootstrapped_runtime().await;
    let request = active_rotation_request(
        &fixture.runtime.sandbox_id,
        2,
        fixture.runtime.clone(),
        credential(2),
    )
    .unwrap();
    let expired = acknowledged_receiver(&fixture, Duration::ZERO);
    assert!(
        rotate_as_sandbox_owner(&fixture.adapter, &fixture.handle, &request, &expired)
            .await
            .is_none()
    );
    let mut foreign = acknowledged_receiver(&fixture, Duration::from_secs(5));
    foreign.handle = RuntimeHandle::new("another-runtime");
    assert!(
        rotate_as_sandbox_owner(&fixture.adapter, &fixture.handle, &request, &foreign)
            .await
            .is_none()
    );
    // Neither reached the runtime.
    assert!(sent_owners(&fixture.backend, "rotate_credential").is_empty());
}

#[test]
fn pending_rotation_selects_exact_scope_and_preserves_previous_key_until_delivery() {
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let old = sandbox.credential.current.clone().unwrap();
    let mut pending = old.clone();
    pending.generation = old.generation + 1;
    pending.provider_key_id = "fixture-next-credential".into();
    pending.grant_fingerprint =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches()).unwrap();
    sandbox.credential.key_generation = pending.generation;
    sandbox.credential.pending = Some(pending.clone());
    assert!(!retained_pending_requires_replacement(&sandbox).unwrap());

    let mut stale = sandbox.clone();
    stale.credential.pending.as_mut().unwrap().grant_fingerprint = "0".repeat(64);
    assert!(retained_pending_requires_replacement(&stale).unwrap());
    assert!(credential_delivery_projection(
        &stale,
        stale.credential.pending.as_ref().unwrap(),
        stale.updated_at.clone(),
    )
    .unwrap()
    .is_none());
    assert!(
        credential_delivery_projection(&sandbox, &old, sandbox.updated_at.clone())
            .unwrap()
            .is_none()
    );

    let revision = sandbox.revision;
    let next = credential_delivery_projection(&sandbox, &pending, sandbox.updated_at.clone())
        .unwrap()
        .unwrap();
    assert_eq!(next.revision, revision + 1);
    assert_eq!(next.credential.current, Some(pending));
    assert!(next.credential.pending.is_none());
    assert!(next.credential.delivered);
    assert!(next
        .credential
        .revoke_debt
        .iter()
        .any(|debt| debt.provider_key_id == old.provider_key_id));
    assert_eq!(next.runtime, sandbox.runtime);
    assert_eq!(next.lifecycle.home, sandbox.lifecycle.home);
}
