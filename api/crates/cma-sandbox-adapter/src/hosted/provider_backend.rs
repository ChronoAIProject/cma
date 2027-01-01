//! Original provider backend state and inventory decisions without a Layer 3 dependency.
use super::provider_backend_policy::contains_provider_sandbox;
use super::provider_identity::CONTROL_PLANE_METADATA;
use super::provider_identity_policy::provider_labels_match;
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::RuntimeObservation;
use std::time::Duration;

pub struct ProviderState<Client, Transport> {
    pub client: Client,
    pub transport: Transport,
    pub ready_timeout: Duration,
    pub ready_poll: Duration,
    pub created_by: String,
}

impl<Client, Transport> ProviderState<Client, Transport> {
    // formal: no decision — Install the original bounded readiness timing and unchanged provider bindings.
    pub fn new(client: Client, transport: Transport, created_by: String) -> Self {
        Self {
            client,
            transport,
            ready_timeout: Duration::from_secs(180),
            ready_poll: Duration::from_millis(500),
            created_by,
        }
    }
}

// formal: blocked — Check the actual creator field in the original provider metadata. | Rust BTreeMap | Apply provider_labels_match before scoped inventory or creation. | provider_binding_control::actual_provider_state_checks_creator_and_all_inventory_rows
pub fn creator_matches(request: &ProviderSandboxRequest, creator: &str) -> bool {
    provider_labels_match(
        request
            .metadata
            .get(CONTROL_PLANE_METADATA)
            .map(String::as_str),
        Some(creator),
    )
}

// formal: blocked — Read the original provider inventory up to the first exact Sandbox. | RuntimeObservation and Rust Vec projection | Apply contains_provider_sandbox to the complete ordered Sandbox identities. | provider_binding_control::actual_provider_state_checks_creator_and_all_inventory_rows
pub fn inventory_contains_sandbox(
    inventory: &[RuntimeObservation<RuntimeHandle>],
    sandbox_id: &str,
) -> bool {
    let ids: Vec<_> = inventory
        .iter()
        .map(|observation| observation.sandbox_id.as_str())
        .collect();
    contains_provider_sandbox(&ids, sandbox_id)
}
