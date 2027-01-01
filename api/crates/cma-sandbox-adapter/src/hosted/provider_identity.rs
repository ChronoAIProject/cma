use std::collections::{BTreeMap, BTreeSet};

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::{RuntimeLifecycle, RuntimeObservation};

use super::provider_identity_policy::{
    provider_candidate_count_allowed, provider_generations_match, provider_identities_match,
    provider_inventory_row_unique, provider_labels_match, provider_lifecycle_bytes_allowed,
    provider_lifecycle_reason_length_allowed, provider_lifecycle_reason_scalar_allowed,
    provider_lifecycle_state_is_unknown, provider_lifecycle_state_scalar_allowed,
    provider_scope_matches, ProviderIdentityRef,
};

use crate::provider_model::{ProviderSandbox, ProviderSandboxRequest};

pub const SANDBOX_METADATA: &str = "cma/sandbox";
pub const CONTROL_PLANE_METADATA: &str = "cma/control-plane";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProviderIdentity {
    pub sandbox_id: String,
    pub generation: u64,
    pub image_sha256: String,
    pub spec_fingerprint: String,
    pub runtime_contract: String,
}

impl ProviderIdentity {
    // formal: no decision — Borrow the exact decoded identity fields without changing their values.
    fn fields(&self) -> ProviderIdentityRef<'_> {
        ProviderIdentityRef {
            sandbox_id: &self.sandbox_id,
            generation: self.generation,
            image_sha256: &self.image_sha256,
            spec_fingerprint: &self.spec_fingerprint,
            runtime_contract: &self.runtime_contract,
        }
    }
}

type Observation = RuntimeObservation<RuntimeHandle>;

pub enum ProviderInventoryRefusal<E> {
    Metadata(E),
    Identity,
    Lifecycle,
}

pub enum ProviderAdoptionRefusal {
    Identity,
    NotRunning,
}

// formal: blocked — Select the first matching handle and require exact running provider identity. | Rust iterator and Contract runtime lifecycle | Apply the exact label and identity checks before the running-state check on the actual observation. | provider_identity::provider_adoption_refuses_identity_before_lifecycle
pub fn select_adoption(
    handle: &RuntimeHandle,
    expected: &ProviderIdentity,
    inventory: Vec<Observation>,
) -> Result<Option<Observation>, ProviderAdoptionRefusal> {
    let observation = inventory.into_iter().find(|observation| {
        provider_labels_match(Some(observation.handle.as_str()), Some(handle.as_str()))
    });
    let Some(observation) = observation else {
        return Ok(None);
    };
    if !observation_matches(&observation, expected) {
        return Err(ProviderAdoptionRefusal::Identity);
    }
    if !observation.lifecycle.is_running() {
        // Exact identity is proven above. Readiness can change while a pod is
        // replaced; leave durable recovery to reconciliation instead of failing
        // the lifecycle operation permanently.
        return Err(ProviderAdoptionRefusal::NotRunning);
    }
    Ok(Some(observation))
}

// formal: blocked — Select the one candidate in the original provider scope. | Provider metadata decoder and Rust collections | Check the actual creator and Sandbox before decoding, check generation, then refuse duplicates before complete validation. | provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
pub fn matching_sandbox<E>(
    request: &ProviderSandboxRequest,
    sandboxes: Vec<ProviderSandbox>,
    provider_request_identity: impl Fn(&ProviderSandboxRequest) -> Result<ProviderIdentity, E>,
    provider_metadata_identity: impl Fn(&BTreeMap<String, String>) -> Result<ProviderIdentity, E>,
) -> Result<Option<ProviderSandbox>, ProviderInventoryRefusal<E>> {
    let identity =
        provider_request_identity(request).map_err(ProviderInventoryRefusal::Metadata)?;
    let mut candidates = Vec::new();
    for sandbox in sandboxes {
        if provider_scope_matches(
            sandbox.metadata.get(SANDBOX_METADATA).map(String::as_str),
            &identity.sandbox_id,
            sandbox
                .metadata
                .get(CONTROL_PLANE_METADATA)
                .map(String::as_str),
            request
                .metadata
                .get(CONTROL_PLANE_METADATA)
                .map(String::as_str),
        ) {
            let candidate = provider_metadata_identity(&sandbox.metadata)
                .map_err(ProviderInventoryRefusal::Metadata)?;
            if provider_generations_match(candidate.generation, identity.generation) {
                candidates.push(sandbox);
            }
        }
    }
    if !provider_candidate_count_allowed(candidates.len()) {
        return Err(ProviderInventoryRefusal::Identity);
    }
    let Some(sandbox) = candidates.into_iter().next() else {
        return Ok(None);
    };
    validate_sandbox_identity(
        request,
        sandbox,
        provider_request_identity,
        provider_metadata_identity,
    )
    .map(Some)
}

// formal: blocked — Validate the decoded request and observed provider identity before reuse. | Provider metadata decoder and Wire identifier | Pass the actual scoped values to the exact identifier and identity rules, preserving decoder refusal order. | provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
pub fn validate_sandbox_identity<E>(
    request: &ProviderSandboxRequest,
    sandbox: ProviderSandbox,
    provider_request_identity: impl Fn(&ProviderSandboxRequest) -> Result<ProviderIdentity, E>,
    provider_metadata_identity: impl Fn(&BTreeMap<String, String>) -> Result<ProviderIdentity, E>,
) -> Result<ProviderSandbox, ProviderInventoryRefusal<E>> {
    let identity =
        provider_request_identity(request).map_err(ProviderInventoryRefusal::Metadata)?;
    if !cma_runtime_wire::provider_finality::identifier(&sandbox.id)
        || !provider_metadata_identity(&sandbox.metadata)
            .is_ok_and(|observed| provider_identities_match(&observed.fields(), &identity.fields()))
        || !provider_labels_match(
            sandbox
                .metadata
                .get(CONTROL_PLANE_METADATA)
                .map(String::as_str),
            request
                .metadata
                .get(CONTROL_PLANE_METADATA)
                .map(String::as_str),
        )
    {
        return Err(ProviderInventoryRefusal::Identity);
    }
    Ok(sandbox)
}

// formal: blocked — Decode only rows owned by the exact creator. | Rust collections and provider metadata decoder | Apply the actual label comparison before the inventory decoder. | provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
pub fn creator_inventory<E>(
    created_by: &str,
    sandboxes: Vec<ProviderSandbox>,
    provider_metadata_identity: impl Fn(&BTreeMap<String, String>) -> Result<ProviderIdentity, E>,
) -> Result<Vec<Observation>, ProviderInventoryRefusal<E>> {
    // A shared provider also hosts generic environments and other services.
    // Only this controller's resources carry its runtime-contract obligations.
    // Filter ownership before decoding that contract; foreign images need no
    // CMA metadata and must never become candidates for orphan reclamation.
    let owned = sandboxes
        .into_iter()
        .filter(|sandbox| {
            provider_labels_match(
                sandbox
                    .metadata
                    .get(CONTROL_PLANE_METADATA)
                    .map(String::as_str),
                Some(created_by),
            )
        })
        .collect();
    provider_inventory(owned, provider_metadata_identity)
}

// formal: blocked — Validate and order the complete provider inventory. | Provider metadata decoder and Rust collections | Check the real set insertions and lifecycle fields before sorting the original identity tuples. | provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
pub fn provider_inventory<E>(
    sandboxes: Vec<ProviderSandbox>,
    provider_metadata_identity: impl Fn(&BTreeMap<String, String>) -> Result<ProviderIdentity, E>,
) -> Result<Vec<Observation>, ProviderInventoryRefusal<E>> {
    let mut handles = BTreeSet::new();
    let mut generations = BTreeSet::new();
    let mut observations = Vec::with_capacity(sandboxes.len());
    for sandbox in sandboxes {
        if !cma_runtime_wire::provider_finality::identifier(&sandbox.id) {
            return Err(ProviderInventoryRefusal::Identity);
        }
        let identity = provider_metadata_identity(&sandbox.metadata)
            .map_err(ProviderInventoryRefusal::Metadata)?;
        let handle = RuntimeHandle(sandbox.id);
        let handle_inserted = handles.insert(handle.clone());
        let generation_inserted = handle_inserted
            .then(|| generations.insert((identity.sandbox_id.clone(), identity.generation)));
        if !provider_inventory_row_unique(handle_inserted, generation_inserted) {
            return Err(ProviderInventoryRefusal::Identity);
        }
        let lifecycle = match sandbox.status {
            Some(status) if valid_status(&status.state, status.reason.as_deref()) => {
                RuntimeLifecycle {
                    state: if provider_lifecycle_state_is_unknown(status.state.trim()) {
                        "unknown".into()
                    } else {
                        status.state
                    },
                    reason: status.reason,
                }
            }
            None => RuntimeLifecycle {
                state: "unknown".into(),
                reason: None,
            },
            Some(_) => {
                return Err(ProviderInventoryRefusal::Lifecycle);
            }
        };
        observations.push(RuntimeObservation {
            sandbox_id: identity.sandbox_id,
            generation: identity.generation,
            handle,
            image_sha256: identity.image_sha256,
            spec_fingerprint: identity.spec_fingerprint,
            runtime_contract: identity.runtime_contract,
            lifecycle,
        });
    }
    observations.sort_by(|left, right| {
        (&left.sandbox_id, left.generation, &left.handle).cmp(&(
            &right.sandbox_id,
            right.generation,
            &right.handle,
        ))
    });
    Ok(observations)
}

// formal: core — Compare the complete actual provider observation and decoded identity. | hosted::provider_identity_policy::provider_identities_match
fn observation_matches(observation: &Observation, expected: &ProviderIdentity) -> bool {
    provider_identities_match(
        &ProviderIdentityRef {
            sandbox_id: &observation.sandbox_id,
            generation: observation.generation,
            image_sha256: &observation.image_sha256,
            spec_fingerprint: &observation.spec_fingerprint,
            runtime_contract: &observation.runtime_contract,
        },
        &expected.fields(),
    )
}

// formal: blocked — Observe actual UTF-8 bytes and Unicode scalars under the provider limits. | Rust str and Unicode iteration | Apply the checked byte, scalar-count and reason-content rules in their original order. | provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
fn valid_status(state: &str, reason: Option<&str>) -> bool {
    provider_lifecycle_bytes_allowed(state.len())
        && state.chars().all(provider_lifecycle_state_scalar_allowed)
        && reason.is_none_or(|reason| {
            provider_lifecycle_reason_length_allowed(reason.chars().count())
                && reason.chars().all(provider_lifecycle_reason_scalar_allowed)
        })
}
