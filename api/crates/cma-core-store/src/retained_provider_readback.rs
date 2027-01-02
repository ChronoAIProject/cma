//! Majority readback of retained Sandbox provider evidence.

use crate::rules::retained_text;
use crate::stored_value::{readable, text, StoredNull};
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding, Sandbox};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::{
    bson::{self, doc, Bson, Document},
    options::ReadConcern,
    Collection,
};
use serde::{Deserialize, Serialize};

pub mod permit_readback_rules;
pub mod revive_forward_replay;
pub mod revive_readback_rules;
pub mod rules;
pub mod settlement_rules;
pub mod source_rules;
pub mod transition_permit_rules;

use rules::{
    dispatched_loss_rollback_matches, loss_rollback_evidence, loss_rollback_path,
    provider_permit_matches, retained_provider_counters_match,
    revive_publication_matches, unlaunched_loss_rollback_matches, DispatchedLossRollback,
    ExpectedRevivePublication, PermitAction, ProviderPermit, RetainedPauseSource,
    RetainedReviveSource, RevivePublication, StoredCounter, UnlaunchedLossRollback,
};
pub use rules::{
    ExpectedProviderPermit, PauseReplayTarget, ProviderClaimVersion, ReviveAllocation,
};

/// The boot and payload that are authorized to receive one retained reopen.
/// A renewed lease can repeat this dispatch. A replacement boot cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviveBatchDispatch {
    pub runtime_id: String,
    pub boot_id: String,
    pub home_identity: String,
    pub payload_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

// formal: blocked — Preserve the dispatch document shape and optional list. | BSON and Serde codecs | The codec takes no decision. | retained_provider_readback::retained_revive_dispatch_preserves_the_bson_record
pub fn encode_revive_dispatch(dispatch: &ReviveBatchDispatch) -> Result<Bson, bson::error::Error> {
    bson::serialize_to_bson(dispatch)
}

// formal: blocked — Decode the original strict dispatch shape. | BSON and Serde codecs | The codec takes no decision. | retained_provider_readback::retained_revive_dispatch_preserves_the_bson_record
pub fn decode_revive_dispatch(value: &Bson) -> Result<ReviveBatchDispatch, bson::error::Error> {
    bson::deserialize_from_bson(value.clone())
}

/// The committed generation and scope of the credential renewal for a Revive.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviveCredentialRenewal {
    generation: u64,
    scope_sha256: String,
}

impl ReviveCredentialRenewal {
    // formal: blocked — Send the exact renewal column, decoder and original scope digest to cma_core_store::retained_provider_readback::source_rules::qualify_admitted_renewal. | BSON and profile codec | Scope fingerprint inputs retain their separate qualification. | retained_provider_readback::admitted_renewal_keeps_the_record_and_scope_order
    pub fn admitted(row: &Document, sandbox: &Sandbox) -> Result<Option<u64>, SandboxStoreError> {
        use source_rules::RenewalColumn;

        let column = match row.get("op_revive_credential_renewal") {
            None => RenewalColumn::Missing,
            Some(Bson::Null) => RenewalColumn::Null,
            Some(value) => RenewalColumn::Present(value),
        };
        source_rules::qualify_admitted_renewal(
            column,
            sandbox.credential.key_generation,
            SandboxStoreError::Conflict,
            |value| {
                let renewal: Self = bson::deserialize_from_bson(value.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Ok((renewal.generation, renewal.scope_sha256))
            },
            |()| Self::scope_fingerprint(sandbox),
        )
    }

    // formal: blocked — Pass the current generation and existing scope digest to cma_core_store::retained_provider_readback::source_rules::qualify_next_renewal_and_scope. | BSON and profile codec | Scope fingerprint inputs retain their separate qualification. | retained_provider_readback::a_renewal_names_the_exact_successor_generation
    pub fn for_next_generation(sandbox: &Sandbox) -> Result<Self, SandboxStoreError> {
        let (generation, scope_sha256) = source_rules::qualify_next_renewal_and_scope(
            sandbox.credential.key_generation,
            SandboxStoreError::Conflict,
            |()| Self::scope_fingerprint(sandbox),
        )?;
        Ok(Self {
            generation,
            scope_sha256,
        })
    }

    // formal: blocked — Encode the existing domain scope tuple. | Profile serializer and Sandbox aggregates | Connection, generation floor and effective reaches need their shared domain qualification on the containing tree. | retained_provider_readback::renewal_fingerprint_uses_the_exact_original_scope_tuple
    fn scope_fingerprint(sandbox: &Sandbox) -> Result<String, SandboxStoreError> {
        let credential = &sandbox.credential;
        layer2_core::profiles::content_digest(&source_rules::credential_scope_digest_input(
            &credential.source,
            credential.effective_reaches(),
            credential.selected_connection(),
            credential.service_access_generation_floor(),
        ))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }
}

/// Qualify the persisted dispatch against the retained source and publication request.
// formal: core — Bind publication to the exact retained dispatch. | BSON and Sandbox projections | Supply the stored image, runtime, boot, generation, home and payload observations. | retained_provider_readback::rules::revive_publication_matches
pub fn check_revive_publication(
    row: &Document,
    sandbox: &Sandbox,
    dispatch: &ReviveBatchDispatch,
    generation: u64,
    payload_sha256: &str,
) -> Result<(), SandboxStoreError> {
    let source = sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .ok_or(SandboxStoreError::Conflict)?;
    let observed = RevivePublication {
        payload: &dispatch.payload_sha256,
        runtime: &dispatch.runtime_id,
        boot: &dispatch.boot_id,
        generation: sandbox.lifecycle.runtime_generation_high_water,
        image: row.get_str("runtime_image").ok(),
        home: &dispatch.home_identity,
    };
    let expected = ExpectedRevivePublication {
        payload: payload_sha256,
        runtime: &source.runtime_id,
        previous_boot: source.boot_id.as_deref(),
        generation,
        image: &source.runtime_version,
        home: sandbox
            .retained_home_recovery()
            .map(|home| home.home_identity.as_str()),
    };
    if revive_publication_matches(&observed, &expected) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// Read the settled rollback evidence used to readmit a lost Revive.
// formal: no decision — Read with cma_core_store::stored_value::readable and supply the path and ordered decoders to cma_core_store::retained_provider_readback::source_rules::qualify_settled_loss_rollback. | BSON and model projections | Native case retained_provider_readback::settled_loss_rollback_distinguishes_missing_and_malformed_text
pub fn settled_loss_rollback(sandbox: &Sandbox, row: &Document) -> Result<bool, SandboxStoreError> {
    let dispatch = row.get("op_revive_dispatch");
    let permit = row.get("op_runtime_transition_permit");
    let read_text = |field: &str| {
        readable(text(row.get(field), StoredNull::IsMalformed), field)
            .map_err(|field| SandboxStoreError::Corrupt(format!("{field} must be a string")))
    };
    let path = loss_rollback_path(
        read_text("op_committed_phase")?,
        read_text("op_revive_rollback_sha256")?,
        dispatch.is_some(),
        permit.is_some(),
        row.contains_key("op_revive_rollback_suspend_permit"),
    );
    let source = sandbox.lifecycle.suspended_runtime.as_deref();
    let home = sandbox.retained_home_recovery();
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    let corrupt = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
    source_rules::qualify_settled_loss_rollback(
        loss_rollback_evidence(path, source, home, dispatch, permit),
        |(source, home)| {
            Ok(unlaunched_loss_rollback_matches(&UnlaunchedLossRollback {
                cause: read_text("op_rollback_cause")?,
                stored_image: read_text("runtime_image")?,
                source_image: &source.runtime_version,
                source_generation: source.provision_generation,
                home_generation: home.source_generation,
                high_water: generation,
            }))
        },
        |dispatch| decode_revive_dispatch(dispatch).map_err(corrupt),
        |permit| bson::deserialize_from_bson::<RuntimeTransitionPermit>(permit.clone())
            .map_err(corrupt),
        |(source, home, dispatch, permit)| {
            dispatched_loss_rollback_matches(&DispatchedLossRollback {
                high_water: generation,
                stopped_generation: source.provision_generation,
                stopped_boot: source.boot_id.as_deref(),
                stopped_runtime: &source.runtime_id,
                home_generation: home.source_generation,
                home_identity: &home.home_identity,
                dispatch_home: &dispatch.home_identity,
                dispatch_boot: &dispatch.boot_id,
                dispatch_runtime: &dispatch.runtime_id,
                permit_runtime: &permit.runtime.0,
                permit_action: permit_action(permit.action),
                permit_generation: permit.generation,
            })
        },
    )
}

/// Read the exact retained row with the caller's phase and deadline guards.
// formal: blocked — Apply the original ordered BSON conjunction and majority read concern. | BSON and MongoDB driver | The caller supplies every guard. Its row is judged by retained_provider_readback::rules::retained_provider_counters_match. | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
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

// formal: blocked — Encode the original ordered BSON terms. | BSON | The caller supplies every guard. | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub fn provider_filter(phase: Document, evidence: Document, deadline: Document) -> Document {
    doc! {"$and": [phase, evidence, deadline]}
}

/// Legacy absence is distinct from a present BSON null or a wrong BSON type.
// formal: blocked — Observe each BSON field once and pass its signed value or shape to the verified rule. | BSON | Decided by retained_provider_readback::rules::retained_provider_counters_match. | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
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

/// Qualify the decoded target and both counters from the same retained row.
// formal: core — Project the BSON counters and use the caller's exact target comparator. | retained_provider_readback::revive_readback_rules::retained_row_matches
pub fn provider_row_matches_target<T>(
    row: &Document,
    expected: (u32, u64),
    stored: Option<T>,
    requested: T,
    same: impl FnOnce(T, T) -> bool,
) -> bool {
    revive_readback_rules::retained_row_matches(
        (read_counter(row.get("op_attempt")), read_counter(row.get("runtime_generation"))),
        expected,
        stored,
        requested,
        same,
    )
}

// formal: blocked — Observe the driver BSON variant and preserve its full signed value. | BSON | The observed variant is judged by retained_provider_readback::rules::retained_provider_counters_match. | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
fn read_counter(value: Option<&Bson>) -> StoredCounter {
    match value {
        None => StoredCounter::Missing,
        Some(Bson::Int32(value)) => StoredCounter::Signed(i64::from(*value)),
        Some(Bson::Int64(value)) => StoredCounter::Signed(*value),
        Some(_) => StoredCounter::InvalidType,
    }
}

/// Compare the exact stored runtime image with the binding's image.
// formal: core — Require the original stored image string. | BSON | Project the stored text and report whether it matched. | rules::retained_text
pub fn provider_image_matches(row: &Document, expected: &str) -> bool {
    retained_text(row.get_str("runtime_image").ok(), expected).is_ok()
}

/// Read the retained source only when the original image is verified.
// formal: no decision — Carry the original source and its image to cma_core_store::retained_provider_readback::source_rules::qualify_verified_revive_source. | BSON and model projections | Native case retained_provider_readback::verified_revive_source_returns_only_the_original_binding
pub fn verified_revive_source<'a>(
    sandbox: &'a Sandbox,
    row: &Document,
) -> Result<&'a RuntimeBinding, SandboxStoreError> {
    let source = sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .map(|source| (source, source.runtime_version.as_str()));
    source_rules::qualify_verified_revive_source(
        source,
        |()| row.get_str("runtime_image"),
        SandboxStoreError::RetainedRuntimeUnverified,
    )
}

/// Return the Pause source only when the durable Home and runtime match the request.
// formal: no decision — Supply the retained runtime, original Home and provider evidence to cma_core_store::retained_provider_readback::source_rules::qualify_pause_provider_source. | BSON and model projections | Native case retained_provider_readback::a_pause_source_needs_a_valid_retained_home
pub fn check_pause_provider_source<'a>(
    sandbox: &'a Sandbox,
    row: &Document,
    target: &PauseReplayTarget<'_>,
) -> Result<&'a RuntimeBinding, SandboxStoreError> {
    source_rules::qualify_pause_provider_source(
        sandbox.runtime.as_ref(),
        target,
        SandboxStoreError::Conflict,
        |()| sandbox.retained_home_recovery(),
        |home| home.validate_for(sandbox),
        |(source, home)| RetainedPauseSource {
            runtime_id: &source.runtime_id,
            boot_id: source.boot_id.as_deref(),
            home_identity: &home.home_identity,
            binding_generation: source.provision_generation,
            generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
            runtime_image: &source.runtime_version,
            stored_image: row.get_str("runtime_image").ok(),
        },
    )
}

/// Check the retained provider source after reading the exact admitted operation.
// formal: no decision — Forward the verified source and original Home, claim and controller evidence to cma_core_store::retained_provider_readback::source_rules::qualify_revive_provider_source. | BSON and model projections | Native case retained_provider_readback::a_revive_source_needs_a_retained_claim_and_a_valid_home
pub fn check_revive_provider_source(
    sandbox: &Sandbox,
    row: &Document,
    requested: &ReviveAllocation<'_>,
) -> Result<(), SandboxStoreError> {
    source_rules::qualify_revive_provider_source(
        verified_revive_source(sandbox, row),
        requested,
        SandboxStoreError::Conflict,
        |()| sandbox.retained_home_recovery(),
        |()| sandbox.lifecycle.home.as_ref(),
        |home| home.receipt.as_ref()
            .and_then(|receipt| receipt.native_authority.as_ref())
            .map(|native| native.sandbox_uid.as_str()),
        |home| home.retained_native_claim().map(|claim| ProviderClaimVersion {
            uid: &claim.uid,
            resource_version: &claim.resource_version,
        }),
        |(source, recovery, controller_uid, claim)| RetainedReviveSource {
            allocation_id: sandbox.id.as_str(),
            runtime_present: sandbox.runtime.is_some(),
            generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
            binding_generation: source.provision_generation,
            home_source_generation: recovery.source_generation,
            claim,
            controller_uid,
        },
        |recovery| recovery.validate_for(sandbox),
        |()| sandbox.require_unpublished_runtime_quiescence(),
    )
}

/// Project the external runtime enum to the two verifier-visible permit actions.
// formal: blocked — Carry the permitted transition into the permit check. | cross-crate state update | Each variant of the runtime contract is matched by name. Decided by retained_provider_readback::rules::provider_permit_matches. | retained_provider_readback::each_runtime_transition_keeps_its_permit_action
pub fn permit_action(action: RuntimeTransitionAction) -> PermitAction {
    match action {
        RuntimeTransitionAction::Suspend => PermitAction::Suspend,
        RuntimeTransitionAction::Resume => PermitAction::Resume,
    }
}

/// Check decoded and proposed permits with the same retained identity rule.
// formal: blocked — Observe the existing runtime permit values for the verifier-visible check. | Runtime permit representation | Decided by retained_provider_readback::rules::provider_permit_matches. | retained_provider_readback::retained_forward_permit_binds_provider_authority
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
// formal: no decision — Pass the decoded permit unchanged to cma_core_store::retained_provider_readback::source_rules::qualify_forward_provider_permit. | BSON and model projections | Native case retained_provider_readback::retained_forward_permit_binds_provider_authority
pub fn read_forward_provider_permit(
    row: &Document,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    source_rules::qualify_forward_provider_permit(
        decode_forward_provider_permit(row),
        |permit| check_provider_permit(permit, expected),
    )
}

// formal: no decision — Pass the exact document read and decoder to cma_core_store::retained_provider_readback::source_rules::decode_forward_permit_observation. | BSON and Serde codecs | Native case retained_provider_readback::retained_forward_permit_binds_provider_authority
fn decode_forward_provider_permit(row: &Document) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    source_rules::decode_forward_permit_observation(
        row.get_document("op_runtime_transition_permit"),
        SandboxStoreError::Conflict,
        |document| bson::deserialize_from_document(document.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string())),
    )
}
