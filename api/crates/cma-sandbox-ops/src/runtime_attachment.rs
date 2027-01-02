use std::sync::Arc;

use cma_sandbox_domain::credential_reaches::canonical_reach_union;
use layer2_core::sandbox::store::SandboxStore;

use layer2_core::sandbox::{RetainedRuntimeHydrator, RuntimeBinding, Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeObservation,
    RuntimeStatus, RuntimeStatusRequest, SandboxAdapter, SandboxSpec,
};

use super::runtime_mapping::sandbox_spec;
use crate::retained_reaches::{retained_reach_groups, RetainedGrant};
use crate::review_rules::{
    self, BoundInspection, Hydration, ObservationAction, RuntimeObservationResult,
};
use crate::rules::{
    exact_retained_binding_source, first_observed_handle, fresh_open_ready, fresh_open_recheck,
    inspection_generation, observed_generation, retained_credential_validation_needed,
    retained_generation, retained_request_route, same_runtime_identity, FreshOpenFailure,
    InspectionGeneration, ObservedGeneration, RetainedRequestRoute, RuntimeBindingEvidence,
};
use crate::runtime_authority_fields::{sandbox_home_fields, sandbox_spec_fields};
use crate::runtime_authority_rules::{exact_hydration_authority, RuntimeAuthority};

use crate::runtime_recovery_request_rules::{
    recovery_request_source, reserved_recovery_generation, reserved_request_binding,
    reserved_request_read, reserved_request_route, retained_request_diagnostic,
    validated_recovery_generation, ReservedRequestRoute, RetainedRequestRefusal,
};

fn request_rejected(refusal: RetainedRequestRefusal) -> AdapterError {
    AdapterError::Rejected(retained_request_diagnostic(refusal).into())
}

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: blocked — Legacy SandboxSpec, credential validator and reaches port; exact_retained_binding_source, retained_credential_validation_needed and retained_request_route prove authority and scope routing | retained_custody::retained_request_route_rule
pub fn retained_runtime_request(
    sandbox: &Sandbox,
    binding: &layer2_core::sandbox::RuntimeBinding,
    deployment: &str,
) -> layer3_adapter::Result<RuntimeAdoptionRequest> {
    let generation = retained_generation(binding.provision_generation)
        .ok_or_else(|| request_rejected(RetainedRequestRefusal::Generation))?;
    let mut spec = sandbox_spec(sandbox, deployment)?;
    spec.runtime_image = crate::rules::retained_request_image(
        spec.runtime_image.as_deref(),
        &binding.runtime_version,
    )
    .map(str::to_owned);
    let source = exact_retained_binding_source(
        RuntimeBindingEvidence {
            boot: binding.boot_id.as_deref(),
            handle: &binding.runtime_id,
            version: &binding.runtime_version,
            generation: binding.provision_generation,
            bound_at: &binding.bound_at,
        },
        sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .map(|binding| RuntimeBindingEvidence {
                boot: binding.boot_id.as_deref(),
                handle: &binding.runtime_id,
                version: &binding.runtime_version,
                generation: binding.provision_generation,
                bound_at: &binding.bound_at,
            }),
        sandbox
            .runtime
            .as_ref()
            .map(|binding| RuntimeBindingEvidence {
                boot: binding.boot_id.as_deref(),
                handle: &binding.runtime_id,
                version: &binding.runtime_version,
                generation: binding.provision_generation,
                bound_at: &binding.bound_at,
            }),
    );
    let credential_generation = sandbox
        .credential
        .current
        .as_ref()
        .map(|current| current.generation);
    let credential_validation =
        retained_credential_validation_needed(source, credential_generation)
            .then(|| sandbox.credential.validate());
    match retained_request_route(
        source,
        credential_generation,
        credential_validation,
        sandbox.credential.service_scope.is_some(),
    ) {
        RetainedRequestRoute::Rendered => {}
        RetainedRequestRoute::Scoped => {
            // A hot revision keeps the startup environment separate from current key custody.
            spec.reaches = sandbox
                .credential
                .runtime_reaches(binding)
                .iter()
                .map(ToString::to_string)
                .collect();
        }
        RetainedRequestRoute::Historical(credential_generation) => {
            // Grants reserve a generation above the previous authority. The suspended
            // binding keeps the scope from before the resumed credential is published.
            let grants = sandbox
                .credential
                .service_grants
                .iter()
                .map(|grant| RetainedGrant {
                    floor: grant.credential_generation_floor,
                    services: &grant.services,
                })
                .collect::<Vec<_>>();
            let groups =
                retained_reach_groups(&sandbox.credential.reaches, &grants, credential_generation);
            let reaches = groups
                .into_iter()
                .flatten()
                .map(|service| (service.as_str(), ()))
                .collect();
            spec.reaches = canonical_reach_union(reaches)
                .into_iter()
                .map(str::to_owned)
                .collect();
        }
        RetainedRequestRoute::InvalidCredential => {
            return Err(request_rejected(RetainedRequestRefusal::Credential));
        }
        RetainedRequestRoute::Foreign => {
            return Err(request_rejected(RetainedRequestRefusal::Foreign));
        }
    }
    Ok(
        RuntimeAdoptionRequest::new(generation, RuntimeHandle::new(&binding.runtime_id), spec)
            .with_expected_image(&binding.runtime_version),
    )
}

/// Reconstruct only the already reserved, same-image failed revival. Both full
/// requests still require independent exact provider/home proof; never substitute
/// a generation read from provider metadata or the high-water fence alone.
#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: no decision — Supply the original reservation, legacy observation, binding and rendered request to cma_sandbox_ops::runtime_recovery_request_rules::reserved_request_route and cma_sandbox_ops::runtime_recovery_request_rules::reserved_recovery_generation. Case retained_custody::runtime_recovery_preserves_original_request_and_refusals.
pub fn reserved_recovery_runtime_request(
    snapshot: &layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot,
    deployment: &str,
) -> layer3_adapter::Result<Option<RuntimeAdoptionRequest>> {
    let reserved = reserved_request_read(
        snapshot.recovery_provision_reservation(),
        RetainedRequestRefusal::Reservation,
    )
    .map_err(request_rejected)?
    .map(|reservation| reservation.generation);
    let sandbox = &snapshot.sandbox;
    let ceiling = sandbox.lifecycle.runtime_generation_high_water;
    let route = match reserved_request_route(reserved, None, ceiling) {
        ReservedRequestRoute::ReadLegacy => reserved_request_route(
            reserved,
            Some(sandbox.legacy_unpublished_allocation()),
            ceiling,
        ),
        route => route,
    };
    let ReservedRequestRoute::ReadBinding(generation) = route else {
        return Ok(None);
    };
    let binding = reserved_request_binding(sandbox.unpublished_recovery_binding())
        .map_err(request_rejected)?;
    let mut request = retained_runtime_request(sandbox, binding, deployment)?;
    let current_spec = sandbox_spec(sandbox, deployment)?;
    request.generation = reserved_recovery_generation(
        &sandbox_spec_fields(&current_spec),
        &sandbox_spec_fields(&request.spec),
        sandbox.admitted_runtime_update_target(),
        &binding.runtime_version,
        generation,
    )
    .map_err(request_rejected)?;
    Ok(Some(request))
}

/// Recovery may have proved the exact pending provider allocation while keeping
/// the older bound source. Use that durable evidence for suspension and the next
/// transition; unrelated retained-binding reconstruction remains unchanged.
#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: no decision — Carry the original request and validated state through cma_sandbox_ops::runtime_recovery_request_rules::recovery_request_source and cma_sandbox_ops::runtime_recovery_request_rules::validated_recovery_generation. Case retained_custody::runtime_recovery_preserves_original_request_and_refusals.
pub fn recovery_runtime_request(
    sandbox: &Sandbox,
    binding: &layer2_core::sandbox::RuntimeBinding,
    deployment: &str,
) -> layer3_adapter::Result<RuntimeAdoptionRequest> {
    let mut request = retained_runtime_request(sandbox, binding, deployment)?;
    let observed = sandbox
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .map(|state| (state, state.validate_for(sandbox)));
    let Some(state) = recovery_request_source(observed).map_err(request_rejected)? else {
        return Ok(request);
    };
    request.generation = validated_recovery_generation(
        state.provider_source_generation(),
        RuntimeBindingEvidence {
            boot: binding.boot_id.as_deref(),
            handle: &binding.runtime_id,
            version: &binding.runtime_version,
            generation: binding.provision_generation,
            bound_at: &binding.bound_at,
        },
        sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .map(|binding| RuntimeBindingEvidence {
                boot: binding.boot_id.as_deref(),
                handle: &binding.runtime_id,
                version: &binding.runtime_version,
                generation: binding.provision_generation,
                bound_at: &binding.bound_at,
            }),
    )
    .map_err(request_rejected)?;
    Ok(request)
}

/// Attach this replica to durable authority without allocating another runtime.
// formal: blocked — Async adapter proof and tuple extraction from inspection | fresh_open_rule
pub async fn adopt_bound_runtime(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    deployment_id: &str,
) -> layer3_adapter::Result<RuntimeHandle> {
    Ok(inspect_bound_runtime(adapter, sandbox, deployment_id)
        .await?
        .0)
}

/// Fresh identity proof and optional capabilities from that same runtime process.
// formal: blocked — Async adapter dispatch forwards to bound inspection with ready admission | public_attachment_refusals_are_distinct
pub async fn inspect_bound_runtime(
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

// formal: blocked — Async inspection uses inspection_generation, first_observed_handle, and observed_generation to qualify provider evidence before building the adoption request | public_attachment_refusals_are_distinct
pub async fn inspect_bound_runtime_after(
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
    let generation =
        match inspection_generation(binding.provision_generation, handle.as_str().as_bytes()) {
            InspectionGeneration::Recorded(generation) => generation,
            InspectionGeneration::Discover { no_list } => {
                // Exact named GET; never fall back to fleet LIST for native handles.
                admission.wait().await?;
                let observations = observe_runtime_or_inventory(adapter, &handle, no_list).await?;
                let handles = observations
                    .iter()
                    .map(|observation| observation.handle.as_str())
                    .collect::<Vec<_>>();
                let index =
                    first_observed_handle(&handles, handle.as_str()).ok_or_else(runtime_absent)?;
                let obs = &observations[index];
                match observed_generation(sandbox.id.as_str(), &obs.sandbox_id, obs.generation) {
                    ObservedGeneration::ForeignSandbox => {
                        return Err(AdapterError::Rejected(
                            "bound runtime belongs to another sandbox".into(),
                        ));
                    }
                    ObservedGeneration::InvalidGeneration => {
                        return Err(AdapterError::Rejected(
                            "bound runtime generation is invalid".into(),
                        ));
                    }
                    ObservedGeneration::Exact(generation) => generation,
                }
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

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: core — Legacy runtime fingerprints and process comparison feed the proved complete bound-inspection refusal order | review_rules::bound_inspection
pub fn validate_bound_inspection(
    sandbox: &Sandbox,
    generation: u64,
    inspected: &RuntimeInspection,
) -> layer3_adapter::Result<()> {
    let binding = sandbox.runtime.as_ref().ok_or_else(runtime_absent)?;
    let observed = &inspected.observation;
    let exact = same_runtime_identity(
        sandbox.id.as_str(),
        &binding.runtime_id,
        generation,
        &observed.sandbox_id,
        observed.handle.as_str(),
        observed.generation,
    );
    let running = observed.lifecycle.is_running();
    let home_required = sandbox.lifecycle.home.is_some();
    let process = inspected
        .status
        .as_ref()
        .filter(|_| home_required && exact && running)
        .map(|status| sandbox.runtime_process_matches(status).map_err(|_| ()));
    match review_rules::bound_inspection(exact, running, home_required, process) {
        BoundInspection::RuntimeRefused => Err(AdapterError::Rejected(
            "provider did not adopt the exact bound runtime".into(),
        )),
        BoundInspection::Ready => Ok(()),
        BoundInspection::MissingStatus => Err(AdapterError::Rejected(
            "runtime process status missing".into(),
        )),
        BoundInspection::InvalidIdentity => Err(AdapterError::Rejected(
            "runtime process identity is invalid".into(),
        )),
        BoundInspection::Replaced => Err(AdapterError::Unavailable(
            "bound runtime process was replaced; durable recovery is pending".into(),
        )),
    }
}

/// Persist this process identity with the first binding, before installation or credentials.
// formal: blocked — Async adapter status and legacy home identity conversion | runtime_identity_rule
pub async fn provisioned_runtime_status(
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

// formal: blocked — Allocate the fixed unavailable message in the legacy AdapterError | public_attachment_refusals_are_distinct
fn runtime_absent() -> AdapterError {
    // Only the reconciler may publish runtime loss against a fresh DB revision.
    AdapterError::Unavailable("bound runtime is unavailable pending reconciliation".into())
}

/// Returns the already-bound handle for a fresh `StartAgent` Open when every
/// identity field verified by Layer 4's `open-complete` guard is present on the
/// durable Sandbox binding, skipping a redundant pre-Open status round-trip.
// formal: core — Legacy Sandbox and home attachment projection feed the exact generation, boot and home proof | rules::fresh_open_ready
pub fn fresh_bound_runtime_handle(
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
    fresh_open_ready(
        sandbox.status == SandboxStatus::Active,
        expected_generation,
        expected_boot_id,
        expected_home_identity,
        &binding.runtime_id,
        binding.provision_generation,
        binding.boot_id.as_deref(),
        &home_identity,
        binding.valid_boot_id(),
    )
    .then(|| RuntimeHandle(binding.runtime_id.clone()))
}

/// Errors on a direct fresh Open that require falling back to a full bound
/// runtime inspection (cold replica cache miss, superseded cached generation,
/// or runtime replacement mismatch before reconciliation).
// formal: core — Project the legacy AdapterError tag and its error text to the proved exact fresh Open retry rule | rules::fresh_open_recheck
pub fn needs_fresh_open_inspection<T>(result: &layer3_adapter::Result<T>) -> bool {
    let failure = match result {
        Err(AdapterError::AccessRevoked) => FreshOpenFailure::AccessRevoked,
        Err(AdapterError::Unavailable(message)) => {
            FreshOpenFailure::Unavailable(message.as_bytes())
        }
        Err(AdapterError::Rejected(message)) => FreshOpenFailure::Rejected(message.as_bytes()),
        _ => FreshOpenFailure::Other,
    };
    fresh_open_recheck(failure)
}

impl RuntimeHydrator {
    // formal: blocked — Arc allocation and trait-object coercion wrap the new retained runtime hydrator | hydration_requires_every_authority_field
    pub fn shared(
        adapter: Arc<dyn SandboxAdapter>,
        deployment: &str,
        store: Arc<dyn SandboxStore>,
    ) -> Arc<dyn RetainedRuntimeHydrator> {
        Arc::new(Self::new(adapter, deployment, store))
    }

    // formal: blocked — Legacy adapter and store trait objects and owned deployment string construct the hydrator | hydration_requires_every_authority_field
    pub fn new(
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

pub struct RuntimeHydrator {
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
    // formal: blocked — Async Sandbox store read supplies both complete authority records to exact_hydration_authority | exact_hydration_authority_rule
    async fn revalidate(&self) -> layer3_adapter::Result<()> {
        let current = self
            .store
            .get_sandbox(&self.expected.id)
            .await
            .map_err(|_| AdapterError::Unavailable("Sandbox binding read unavailable".into()))?
            .ok_or_else(runtime_absent)?;
        let current_home = sandbox_home_fields(current.lifecycle.home.as_deref());
        let expected_home = sandbox_home_fields(self.expected.lifecycle.home.as_deref());
        if !exact_hydration_authority(
            RuntimeAuthority {
                status: current.status.as_str(),
                owner: current.owner.as_str(),
                runtime: current
                    .runtime
                    .as_ref()
                    .map(|binding| RuntimeBindingEvidence {
                        boot: binding.boot_id.as_deref(),
                        handle: &binding.runtime_id,
                        version: &binding.runtime_version,
                        generation: binding.provision_generation,
                        bound_at: &binding.bound_at,
                    }),
                home: &current_home,
                high_water: current.lifecycle.runtime_generation_high_water,
            },
            RuntimeAuthority {
                status: self.expected.status.as_str(),
                owner: self.expected.owner.as_str(),
                runtime: self
                    .expected
                    .runtime
                    .as_ref()
                    .map(|binding| RuntimeBindingEvidence {
                        boot: binding.boot_id.as_deref(),
                        handle: &binding.runtime_id,
                        version: &binding.runtime_version,
                        generation: binding.provision_generation,
                        bound_at: &binding.bound_at,
                    }),
                home: &expected_home,
                high_water: self.expected.lifecycle.runtime_generation_high_water,
            },
        ) {
            return Err(AdapterError::Rejected(
                "authorized Sandbox binding changed".into(),
            ));
        }
        Ok(())
    }
}

/// Hydrates a cold replica's in-memory adapter state for an already-Active
/// bound Sandbox without re-running assignment or claiming agent ownership.
// formal: blocked — Async native adapter hydration and exact retained binding request reconstruction | runtime_identity_rule
pub async fn hydrate_bound_runtime(
    adapter: &dyn SandboxAdapter,
    deployment: &str,
    store: &dyn SandboxStore,
    sandbox: &Sandbox,
    runtime: &RuntimeBinding,
    verify_boot: bool,
) -> layer3_adapter::Result<()> {
    let decision = review_rules::hydration_decision(
        crate::rules::byte_prefix(runtime.runtime_id.as_bytes(), b"agent-sandbox:"),
        verify_boot,
        runtime.boot_id.as_deref(),
    );
    if decision == Hydration::Skip {
        return Ok(());
    }
    let request = retained_runtime_request(sandbox, runtime, deployment)?;
    let boot_id = match decision {
        Hydration::Hydrate(boot_id) => boot_id,
        Hydration::MissingBoot => {
            return Err(AdapterError::Rejected(
                "retained runtime has no admitted boot".into(),
            ))
        }
        Hydration::Skip => return Ok(()),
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
// formal: blocked — Async hydration produces the outcome used by takeover_runtime_ready before returning a handle from fresh_open_ready | direct_open_requires_successful_takeover_hydration
pub async fn direct_open_runtime(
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
    let hydration = if takeover {
        match sandbox.runtime.as_ref() {
            Some(binding) => Some(
                hydrate_bound_runtime(adapter, deployment, store, sandbox, binding, false)
                    .await
                    .map_err(|_| ()),
            ),
            None => None,
        }
    } else {
        None
    };
    review_rules::takeover_runtime_ready(takeover, hydration).then_some(handle)
}

// formal: blocked — Async numbered adapter request publishes the supplied Open and its attachment | public_attachment_refusals_are_distinct
pub async fn open_agent_once(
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
    // formal: blocked — Async trait dispatch forwards to native hydration with the boot check enabled | hydration_requires_every_authority_field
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

// formal: blocked — Async provider observation and fallback calls follow runtime_observation_handle with the actual requested and returned handles | exact_observation_never_falls_back_to_fleet_listing
pub async fn observe_runtime_or_inventory(
    adapter: &dyn SandboxAdapter,
    handle: &RuntimeHandle,
    no_list: bool,
) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
    let observed = if let Some(recovery) = adapter.runtime_recovery() {
        Some(recovery.observe_runtime(handle).await)
    } else {
        None
    };
    let evidence = match &observed {
        Some(Ok(Some(obs))) => RuntimeObservationResult::Found(obs.handle.as_str()),
        Some(Ok(None)) => RuntimeObservationResult::Empty,
        Some(Err(AdapterError::Unsupported(_))) => RuntimeObservationResult::Unsupported,
        Some(Err(_)) => RuntimeObservationResult::OtherError,
        None => RuntimeObservationResult::MissingPort,
    };
    match review_rules::runtime_observation_handle(no_list, handle.as_str(), evidence) {
        ObservationAction::Exact => {
            let Some(Ok(Some(obs))) = observed else {
                unreachable!("exact observation has a runtime")
            };
            Ok(vec![obs])
        }
        ObservationAction::Empty => Ok(Vec::new()),
        ObservationAction::WrongHandle => Err(AdapterError::Rejected(
            "provider returned a different runtime handle".into(),
        )),
        ObservationAction::OriginalError => {
            let Some(Err(error)) = observed else {
                unreachable!("observation error is retained")
            };
            Err(error)
        }
        ObservationAction::Unavailable => Err(AdapterError::Unavailable(
            "exact bound runtime observation is unavailable".into(),
        )),
        ObservationAction::Fleet => adapter.runtime_inventory().await,
    }
}
