//! Majority readback of retained Sandbox provider evidence.

use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding, Sandbox};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::{
    bson::{self, doc, Bson, Document},
    options::ReadConcern,
    Collection,
};

pub mod rules;

pub use rules::ExpectedProviderPermit;
use rules::{
    provider_permit_matches, retained_provider_counters_match, runtime_image_matches, PermitAction,
    ProviderPermit, StoredCounter,
};

/// Read the exact retained row with the caller's phase and deadline guards.
// formal: blocked — Apply the original ordered BSON conjunction and majority read concern. | BSON and MongoDB driver | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub async fn read_provider_row(
    sandboxes: &Collection<Document>,
    phase: Document,
    evidence: Document,
    deadline: Document,
) -> mongodb::error::Result<Option<Document>> {
    sandboxes
        .find_one(provider_filter(phase, evidence, deadline))
        .read_concern(ReadConcern::majority())
        .await
}

// formal: blocked — Encode the original ordered BSON terms. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub fn provider_filter(phase: Document, evidence: Document, deadline: Document) -> Document {
    doc! {"$and": [phase, evidence, deadline]}
}

/// Legacy absence is distinct from a present BSON null or a wrong BSON type.
// formal: blocked — Observe each BSON field once and pass its signed value or shape to the verified rule. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub fn provider_row_matches(
    row: &Document,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    retained_provider_counters_match(
        read_counter(row.get("op_attempt")),
        read_counter(row.get("runtime_generation")),
        expected_attempt,
        expected_generation,
    )
}

// formal: blocked — Observe the driver BSON variant and preserve its full signed value. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
fn read_counter(value: Option<&Bson>) -> StoredCounter {
    match value {
        None => StoredCounter::Missing,
        Some(Bson::Int32(value)) => StoredCounter::Signed(i64::from(*value)),
        Some(Bson::Int64(value)) => StoredCounter::Signed(*value),
        Some(_) => StoredCounter::InvalidType,
    }
}

/// Compare the exact stored runtime image with the binding's image.
// formal: blocked — Observe the BSON string and compare through the verified rule. | BSON | retained_provider_readback::retained_runtime_image_is_an_exact_bson_string
pub fn provider_image_matches(row: &Document, expected: &str) -> bool {
    runtime_image_matches(row.get_str("runtime_image").ok(), expected)
}

/// Read the retained source only when the original image is verified.
// formal: blocked — Qualify the decoded runtime binding with the original BSON image rule. | Sandbox and BSON | retained_provider_readback::retained_runtime_image_is_an_exact_bson_string
pub fn verified_revive_source<'a>(
    sandbox: &'a Sandbox,
    row: &Document,
) -> Result<&'a RuntimeBinding, SandboxStoreError> {
    sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .filter(|source| provider_image_matches(row, &source.runtime_version))
        .ok_or(SandboxStoreError::RetainedRuntimeUnverified)
}

/// Project the external runtime enum to the two verifier-visible permit actions.
// formal: no decision — Map each runtime enum variant directly to its matching storage check.
pub fn permit_action(action: RuntimeTransitionAction) -> PermitAction {
    match action {
        RuntimeTransitionAction::Suspend => PermitAction::Suspend,
        RuntimeTransitionAction::Resume => PermitAction::Resume,
    }
}

/// Check decoded and proposed permits with the same retained identity rule.
// formal: blocked — Observe the existing runtime permit values for the verifier-visible check. | Runtime permit representation | retained_provider_readback::retained_forward_permit_binds_provider_authority
pub fn check_provider_permit(
    permit: &RuntimeTransitionPermit,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<(), SandboxStoreError> {
    let observed = ProviderPermit {
        operation_id: &permit.operation_id,
        action: permit_action(permit.action),
        runtime_id: &permit.runtime.0,
        generation: permit.generation,
        controller_uid: &permit.controller_uid,
        resource_version: &permit.resource_version,
    };
    if !provider_permit_matches(&observed, expected) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Decode the forward permit and qualify it for the original provider effect.
// formal: blocked — Preserve BSON shape and typed decode errors before the verified identity check. | BSON | retained_provider_readback::retained_forward_permit_binds_provider_authority
pub fn read_forward_provider_permit(
    row: &Document,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let permit = bson::deserialize_from_document(
        row.get_document("op_runtime_transition_permit")
            .map_err(|_| SandboxStoreError::Conflict)?
            .clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    check_provider_permit(&permit, expected)?;
    Ok(permit)
}
