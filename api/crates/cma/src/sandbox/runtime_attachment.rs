use std::sync::Arc;

use layer2_core::sandbox::store::SandboxStore;

use layer2_core::sandbox::{
    lifecycle::MajorOpKind, RetainedRuntimeHydrator, RuntimeBinding, Sandbox, SandboxStatus,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeObservation,
    RuntimeStatus, RuntimeStatusRequest, SandboxAdapter, SandboxSpec,
};

use super::runtime_mapping::sandbox_spec;

pub(crate) fn native_pause_teardown(sandbox: &Sandbox) -> bool {
    sandbox.lifecycle.home.is_some()
        && sandbox
            .runtime
            .as_ref()
            .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:"))
        && sandbox.operation_lease().is_some_and(|lease| {
            matches!(
                (sandbox.status, lease.op_kind),
                (SandboxStatus::Pausing, MajorOpKind::PauseSandbox)
                    | (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage)
            )
        })
}

pub(crate) fn retained_runtime_request(
    sandbox: &Sandbox,
    binding: &layer2_core::sandbox::RuntimeBinding,
    deployment: &str,
) -> layer3_adapter::Result<RuntimeAdoptionRequest> {
    let generation = binding
        .provision_generation
        .filter(|generation| *generation > 0)
        .ok_or_else(|| AdapterError::Rejected("retained runtime generation is absent".into()))?;
    let mut spec = sandbox_spec(sandbox, deployment)?;
    if spec.runtime_image.is_some() {
        spec.runtime_image = Some(binding.runtime_version.clone());
    }
    if sandbox.lifecycle.suspended_runtime.as_deref() == Some(binding) {
        // Grants are append-only and reserve a credential generation above the
        // previous authority. While this binding is suspended, managed custody
        // stays unchanged: the expanded credential is published only after the
        // resumed binding clears suspended_runtime. Reconstruct its old scope,
        // including earlier grants, rather than assigning new grants to old CRD
        // identity. The adapter still verifies the exact rendered old request.
        let current = sandbox
            .credential
            .current
            .as_ref()
            .filter(|current| current.generation > 0 && sandbox.credential.validate())
            .ok_or_else(|| {
                AdapterError::Rejected("suspended runtime credential scope is absent".into())
            })?;
        spec.reaches = if sandbox.credential.service_scope.is_some() {
            // Hot credential revisions retain the startup environment separately.
            // Credential custody now describes the current key, not the old Pod
            // template, so a credential generation cannot reconstruct that template.
            sandbox
                .credential
                .runtime_reaches(binding)
                .iter()
                .map(ToString::to_string)
                .collect()
        } else {
            sandbox
                .credential
                .reaches
                .iter()
                .chain(
                    sandbox
                        .credential
                        .service_grants
                        .iter()
                        .filter(|grant| grant.credential_generation_floor < current.generation)
                        .flat_map(|grant| &grant.services),
                )
                .map(ToString::to_string)
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect()
        };
    } else if sandbox.runtime.as_ref() != Some(binding) {
        return Err(AdapterError::Rejected(
            "retained runtime binding is not current or suspended".into(),
        ));
    }
    Ok(
        RuntimeAdoptionRequest::new(generation, RuntimeHandle::new(&binding.runtime_id), spec)
            .with_expected_image(&binding.runtime_version),
    )
}

/// Reconstruct only the already reserved, same-image failed revival. Both full
/// requests still require independent exact provider/home proof; never substitute
/// a generation read from provider metadata or the high-water fence alone.
pub(crate) fn reserved_recovery_runtime_request(
    snapshot: &layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot,
    deployment: &str,
) -> layer3_adapter::Result<Option<RuntimeAdoptionRequest>> {
    let invalid = || AdapterError::Rejected("failed recovery reservation changed".into());
    let generation = snapshot
        .recovery_provision_reservation()
        .map_err(|_| invalid())?
        .map(|reservation| reservation.generation)
        .or_else(|| {
            snapshot
                .sandbox
                .legacy_unpublished_allocation()
                .then_some(snapshot.sandbox.lifecycle.runtime_generation_high_water)
        });
    let Some(generation) = generation else {
        return Ok(None);
    };
    let sandbox = &snapshot.sandbox;
    let binding = sandbox.unpublished_recovery_binding().ok_or_else(invalid)?;
    let mut request = retained_runtime_request(sandbox, binding, deployment)?;
    if sandbox_spec(sandbox, deployment)? != request.spec
        || sandbox
            .admitted_runtime_update_target()
            .is_some_and(|image| image != binding.runtime_version)
    {
        return Err(invalid());
    }
    // This candidate is never authority by itself. The caller must prove the
    // complete rendered request and original retained graph independently.
    request.generation = generation;
    Ok(Some(request))
}

/// Recovery may have proved the exact pending provider allocation while keeping
/// the older bound source. Use that durable evidence for suspension and the next
/// transition; unrelated retained-binding reconstruction remains unchanged.
pub(crate) fn recovery_runtime_request(
    sandbox: &Sandbox,
    binding: &layer2_core::sandbox::RuntimeBinding,
    deployment: &str,
) -> layer3_adapter::Result<RuntimeAdoptionRequest> {
    let mut request = retained_runtime_request(sandbox, binding, deployment)?;
    if let Some(state) = &sandbox.lifecycle.unpublished_recovery {
        state
            .validate_for(sandbox)
            .map_err(|_| AdapterError::Rejected("admitted recovery allocation changed".into()))?;
        if sandbox.lifecycle.suspended_runtime.as_deref() != Some(binding) {
            return Err(AdapterError::Rejected(
                "recovery allocation has no exact retained source".into(),
            ));
        }
        request.generation = state.provider_source_generation();
    }
    Ok(request)
}

/// Attach this replica to durable authority without allocating another runtime.
pub(crate) async fn adopt_bound_runtime(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    deployment_id: &str,
) -> layer3_adapter::Result<RuntimeHandle> {
    Ok(inspect_bound_runtime(adapter, sandbox, deployment_id)
        .await?
        .0)
}

/// Fresh identity proof and optional capabilities from that same runtime process.
pub(crate) async fn inspect_bound_runtime(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    deployment_id: &str,
) -> layer3_adapter::Result<(RuntimeHandle, Option<RuntimeStatus>)> {
    inspect_bound_runtime_after(
        adapter,
        sandbox,
        deployment_id,
        &layer3_adapter::InspectionAdmission::ready(),
    )
    .await
}

pub(crate) async fn inspect_bound_runtime_after(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    deployment_id: &str,
    admission: &layer3_adapter::InspectionAdmission,
) -> layer3_adapter::Result<(RuntimeHandle, Option<RuntimeStatus>)> {
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or_else(|| AdapterError::Unavailable("sandbox runtime is not bound".into()))?;
    let handle = RuntimeHandle(binding.runtime_id.clone());
    let generation = match binding.provision_generation {
        Some(generation) => generation,
        None => {
            // Exact named GET; never fall back to fleet LIST for native handles.
            admission.wait().await?;
            let no_list = handle.0.starts_with("agent-sandbox:");
            let obs = observe_runtime_or_inventory(adapter, &handle, no_list)
                .await?
                .into_iter()
                .find(|obs| obs.handle == handle)
                .ok_or_else(runtime_absent)?;
            if obs.sandbox_id != sandbox.id.as_str() || obs.generation == 0 {
                let msg = if obs.sandbox_id != sandbox.id.as_str() {
                    "bound runtime belongs to another sandbox"
                } else {
                    "bound runtime generation is invalid"
                };
                return Err(AdapterError::Rejected(msg.into()));
            }
            obs.generation
        }
    };
    let request = RuntimeAdoptionRequest::new(
        generation,
        handle.clone(),
        sandbox_spec(sandbox, deployment_id)?,
    )
    .with_expected_image(&binding.runtime_version);
    let inspected = adapter
        .inspect_runtime_after(&request, admission)
        .await?
        .ok_or_else(runtime_absent)?;
    validate_bound_inspection(sandbox, generation, &inspected)?;
    Ok((handle, inspected.status))
}

pub(crate) fn validate_bound_inspection(
    sandbox: &Sandbox,
    generation: u64,
    inspected: &RuntimeInspection,
) -> layer3_adapter::Result<()> {
    let binding = sandbox.runtime.as_ref().ok_or_else(runtime_absent)?;
    let observed = &inspected.observation;
    if observed.handle.as_str() != binding.runtime_id
        || observed.sandbox_id != sandbox.id.as_str()
        || observed.generation != generation
        || !observed.lifecycle.is_running()
    {
        return Err(AdapterError::Rejected(
            "provider did not adopt the exact bound runtime".into(),
        ));
    }
    if sandbox.lifecycle.home.is_some() {
        let status = inspected
            .status
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("runtime process status missing".into()))?;
        if !sandbox
            .runtime_process_matches(status)
            .map_err(|_| AdapterError::Rejected("runtime process identity is invalid".into()))?
        {
            return Err(AdapterError::Unavailable(
                "bound runtime process was replaced; durable recovery is pending".into(),
            ));
        }
    }
    Ok(())
}

/// Persist this process identity with the first binding, before installation or credentials.
pub(super) async fn provisioned_runtime_status(
    adapter: &dyn SandboxAdapter,
    spec: &SandboxSpec,
    handle: &RuntimeHandle,
    generation: u64,
) -> layer3_adapter::Result<Option<RuntimeStatus>> {
    let Some(home) = &spec.home_volume else {
        return Ok(None);
    };
    let status = adapter.runtime_status(handle).await?;
    status.validate_for(&RuntimeStatusRequest {
        sandbox_id: spec.sandbox_id.clone(),
        generation,
        home_identity: home.identity()?,
    })?;
    Ok(Some(status))
}

fn runtime_absent() -> AdapterError {
    // Only the reconciler may publish runtime loss against a fresh DB revision.
    AdapterError::Unavailable("bound runtime is unavailable pending reconciliation".into())
}

/// Returns the already-bound handle for a fresh `StartAgent` Open when every
/// identity field verified by Layer 4's `open-complete` guard is present on the
/// durable Sandbox binding, skipping a redundant pre-Open status round-trip.
pub(crate) fn fresh_bound_runtime_handle(
    sandbox: &Sandbox,
    expected_generation: u64,
    expected_boot_id: &str,
    expected_home_identity: &str,
) -> Option<RuntimeHandle> {
    if sandbox.status != SandboxStatus::Active
        || expected_generation == 0
        || expected_boot_id.is_empty()
        || expected_home_identity.is_empty()
    {
        return None;
    }
    let binding = sandbox.runtime.as_ref()?;
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|attachment| attachment.identity().ok())?;
    (!binding.runtime_id.is_empty()
        && binding.provision_generation == Some(expected_generation)
        && binding.valid_boot_id()
        && binding.boot_id.as_deref() == Some(expected_boot_id)
        && home_identity == expected_home_identity)
        .then(|| RuntimeHandle(binding.runtime_id.clone()))
}

/// Errors on a direct fresh Open that require falling back to a full bound
/// runtime inspection (cold replica cache miss, superseded cached generation,
/// or runtime replacement mismatch before reconciliation).
pub(crate) fn needs_fresh_open_inspection<T>(result: &layer3_adapter::Result<T>) -> bool {
    match result {
        Err(AdapterError::AccessRevoked) => true,
        Err(AdapterError::Unavailable(message)) => message.starts_with("unknown runtime "),
        Err(AdapterError::Rejected(message)) => message.starts_with("runtime_mutation_identity:"),
        _ => false,
    }
}

impl RuntimeHydrator {
    pub(crate) fn shared(
        adapter: Arc<dyn SandboxAdapter>,
        deployment: &str,
        store: Arc<dyn SandboxStore>,
    ) -> Arc<dyn RetainedRuntimeHydrator> {
        Arc::new(Self::new(adapter, deployment, store))
    }

    pub(crate) fn new(
        adapter: Arc<dyn SandboxAdapter>,
        deployment: &str,
        store: Arc<dyn SandboxStore>,
    ) -> Self {
        Self {
            adapter,
            deployment: deployment.into(),
            store,
        }
    }
}

pub(crate) struct RuntimeHydrator {
    adapter: Arc<dyn SandboxAdapter>,
    deployment: String,
    store: Arc<dyn SandboxStore>,
}

struct HydrationAuthority<'a> {
    store: &'a dyn SandboxStore,
    expected: &'a Sandbox,
}

#[async_trait::async_trait]
impl layer3_adapter::RetainedRuntimeAuthority for HydrationAuthority<'_> {
    async fn revalidate(&self) -> layer3_adapter::Result<()> {
        let current = self
            .store
            .get_sandbox(&self.expected.id)
            .await
            .map_err(|_| AdapterError::Unavailable("Sandbox binding read unavailable".into()))?
            .ok_or_else(runtime_absent)?;
        if current.status != SandboxStatus::Active
            || current.status != self.expected.status
            || current.owner != self.expected.owner
            || current.runtime != self.expected.runtime
            || current.lifecycle.home != self.expected.lifecycle.home
            || current.lifecycle.runtime_generation_high_water
                != self.expected.lifecycle.runtime_generation_high_water
        {
            return Err(AdapterError::Rejected(
                "authorized Sandbox binding changed".into(),
            ));
        }
        Ok(())
    }
}

/// Hydrates a cold replica's in-memory adapter state for an already-Active
/// bound Sandbox without re-running assignment or claiming agent ownership.
pub(crate) async fn hydrate_bound_runtime(
    adapter: &dyn SandboxAdapter,
    deployment: &str,
    store: &dyn SandboxStore,
    sandbox: &Sandbox,
    runtime: &RuntimeBinding,
    verify_boot: bool,
) -> layer3_adapter::Result<()> {
    if !runtime.runtime_id.starts_with("agent-sandbox:") {
        return Ok(());
    }
    let request = retained_runtime_request(sandbox, runtime, deployment)?;
    let boot_id = if verify_boot {
        Some(runtime.boot_id.as_deref().ok_or_else(|| {
            AdapterError::Rejected("retained runtime has no admitted boot".into())
        })?)
    } else {
        None
    };
    let authority = HydrationAuthority {
        store,
        expected: sandbox,
    };
    adapter
        .hydrate_retained_runtime(&request, boot_id, &authority)
        .await
}

/// Returns a ready handle for direct `StartAgent` Open on fresh or takeover
/// attempts, hydrating cold-replica adapter state on takeover when needed.
pub(crate) async fn direct_open_runtime(
    adapter: &dyn SandboxAdapter,
    deployment: &str,
    store: &dyn SandboxStore,
    sandbox: &Sandbox,
    (expected_generation, expected_boot_id, expected_home_identity): (u64, &str, &str),
    takeover: bool,
) -> Option<RuntimeHandle> {
    let handle = fresh_bound_runtime_handle(
        sandbox,
        expected_generation,
        expected_boot_id,
        expected_home_identity,
    )?;
    if takeover {
        let binding = sandbox.runtime.as_ref()?;
        hydrate_bound_runtime(adapter, deployment, store, sandbox, binding, false)
            .await
            .ok()?;
    }
    Some(handle)
}

pub(crate) async fn open_agent_once(
    adapter: &dyn SandboxAdapter,
    runtime: &RuntimeHandle,
    request: &layer3_adapter::wire::v4::OpenAgentCompleteRequest,
    options: layer3_adapter::RuntimeOptions,
) -> layer3_adapter::Result<layer3_adapter::wire::v4::OpenAgentCompleteResponse> {
    let attachment =
        layer3_adapter::AgentOpenRequest::new(request.request.rt_op_id.clone(), options, None);
    layer3_adapter::hosted::with_numbered_access_tool_request(
        attachment,
        adapter.open_agent_complete(runtime, request),
    )
    .await
}

#[async_trait::async_trait]
impl RetainedRuntimeHydrator for RuntimeHydrator {
    async fn hydrate(
        &self,
        sandbox: &Sandbox,
        runtime: &RuntimeBinding,
    ) -> layer3_adapter::Result<()> {
        hydrate_bound_runtime(
            self.adapter.as_ref(),
            &self.deployment,
            self.store.as_ref(),
            sandbox,
            runtime,
            true,
        )
        .await
    }
}

pub(super) async fn observe_runtime_or_inventory(
    adapter: &dyn SandboxAdapter,
    handle: &RuntimeHandle,
    no_list: bool,
) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
    if let Some(recovery) = adapter.runtime_recovery() {
        match recovery.observe_runtime(handle).await {
            Ok(Some(obs)) if obs.handle != *handle => {
                let msg = "provider returned a different runtime handle";
                return Err(AdapterError::Rejected(msg.into()));
            }
            Ok(Some(obs)) => return Ok(vec![obs]),
            Ok(None) => return Ok(Vec::new()),
            Err(AdapterError::Unsupported(_)) if !no_list => {}
            Err(error) => return Err(error),
        }
    } else if no_list {
        let msg = "exact bound runtime observation is unavailable";
        return Err(AdapterError::Unavailable(msg.into()));
    }
    adapter.runtime_inventory().await
}
