use super::*;
use crate::hosted_provider_identity::{
    self, ProviderAdoptionRefusal, ProviderInventoryRefusal,
};

// formal: blocked — Project the original adoption refusal. | Provider metadata and error projection | Apply the Adapter inventory decision and carry the original Layer 3 refusal. | hosted::live::provider_backend::tests::exact_adoption_distinguishes_absence_identity_mismatch_and_non_running_state
pub(super) fn select_adoption(
    handle: &RuntimeHandle,
    expected: &ProviderIdentity,
    inventory: Vec<RuntimeObservation>,
) -> crate::Result<Option<RuntimeObservation>> {
    hosted_provider_identity::select_adoption(handle, expected, inventory).map_err(|error| {
        match error {
            ProviderAdoptionRefusal::Identity => identity_mismatch(),
            ProviderAdoptionRefusal::NotRunning => {
                AdapterError::Unavailable(format!("provider runtime {} is not running", handle.0))
            }
        }
    })
}

// formal: blocked — Use the exact request and provider metadata decoders before candidate reuse. | Provider metadata and error projection | Apply the Adapter inventory decision and carry the original Layer 3 refusal. | hosted::live::provider_backend::tests::another_creators_matching_sandbox_id_cannot_be_adopted_or_bound
pub(super) fn matching_sandbox(
    request: &ProviderSandboxRequest,
    sandboxes: Vec<ProviderSandbox>,
) -> crate::Result<Option<ProviderSandbox>> {
    hosted_provider_identity::matching_sandbox(
        request,
        sandboxes,
        provider_request_identity,
        provider_metadata_identity,
    )
    .map_err(inventory_error)
}

// formal: blocked — Use the same provider metadata decoders when validating a returned runtime. | Provider metadata and error projection | Apply the Adapter inventory decision and carry the original Layer 3 refusal. | hosted::live::provider_backend::tests::another_creators_matching_sandbox_id_cannot_be_adopted_or_bound
pub(super) fn validate_sandbox_identity(
    request: &ProviderSandboxRequest,
    sandbox: ProviderSandbox,
) -> crate::Result<ProviderSandbox> {
    hosted_provider_identity::validate_sandbox_identity(
        request,
        sandbox,
        provider_request_identity,
        provider_metadata_identity,
    )
    .map_err(inventory_error)
}

// formal: blocked — Use the actual creator label and metadata decoder for observed provider inventory. | Provider metadata and error projection | Apply the Adapter inventory decision and carry the original Layer 3 refusal. | hosted::live::provider_backend::tests::shared_provider_inventory_parses_only_this_controllers_runtimes
pub(super) fn creator_inventory(
    created_by: &str,
    sandboxes: Vec<ProviderSandbox>,
) -> crate::Result<Vec<RuntimeObservation>> {
    hosted_provider_identity::creator_inventory(created_by, sandboxes, provider_metadata_identity)
        .map_err(inventory_error)
}

#[cfg(test)]
pub(super) fn provider_inventory(
    sandboxes: Vec<ProviderSandbox>,
) -> crate::Result<Vec<RuntimeObservation>> {
    hosted_provider_identity::provider_inventory(sandboxes, provider_metadata_identity)
        .map_err(inventory_error)
}

// formal: blocked — Keep the original error details and convert the independent inventory refusals. | Provider metadata and error projection | Apply the Adapter inventory decision and carry the original Layer 3 refusal. | hosted::live::provider_backend::tests::inventory_fails_closed_on_unlabelled_malformed_or_duplicate_rows
fn inventory_error(error: ProviderInventoryRefusal<AdapterError>) -> AdapterError {
    match error {
        ProviderInventoryRefusal::Metadata(error) => error,
        ProviderInventoryRefusal::Identity => identity_mismatch(),
        ProviderInventoryRefusal::Lifecycle => {
            AdapterError::Rejected("provider sandbox has an invalid lifecycle status".into())
        }
    }
}

// formal: no decision — Construct the original fixed provider identity diagnostic.
pub(super) fn identity_mismatch() -> AdapterError {
    AdapterError::Rejected(
        "provider sandbox identity is ambiguous or belongs to another specification".into(),
    )
}
