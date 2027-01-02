//! Majority readback of retained Sandbox provider evidence.

use crate::rules::retained_text;
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding, Sandbox};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use layer3_adapter::RuntimeTransitionPermit;
use mongodb::{
    bson::{self, doc, Bson, Document},
    options::ReadConcern,
    Collection,
};
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub mod rejected_mint_rules;
#[doc(hidden)]
pub mod revive_dispatch_rules;
pub mod revive_forward_companions;
pub mod permit_readback_rules;
pub mod revive_forward_replay;
#[doc(hidden)]
pub mod revive_issuance_rules;
pub mod revive_readback_rules;
pub mod revive_rollback_terminal;
pub mod rules;
pub mod settlement_rules;
pub mod source_rules;
pub mod transition_permit_rules;

use settlement_rules::{revive_terminal_commit_matches, ReviveTerminalBinding, ReviveTerminalWitness};
use rules::{
    dispatched_loss_rollback_matches, loss_rollback_evidence, loss_rollback_path,
    next_credential_generation, pause_source_authority_matches, provider_permit_matches,
    retained_provider_counters_match, revive_credential_generation_matches,
    revive_publication_matches, revive_source_authority_matches, unlaunched_loss_rollback_matches,
    provider_permit_view, DispatchedLossRollback, ExpectedRevivePublication, LossRollbackEvidence,
    RetainedPauseSource, RetainedReviveSource, RevivePublication, StoredCounter,
    UnlaunchedLossRollback,
};
pub use rules::{
    permit_action, ExpectedProviderPermit, PauseReplayTarget, ProviderClaimVersion, ReviveAllocation,
};

// formal: blocked — Project the stored scalar custody and compare it with the prepared predicate and terminal update. | BSON Document | Decided by settlement_rules::revive_terminal_commit_matches and work_schema::settled_rollback::rules::receipt_integer. | retained_revive_readback::a_revive_terminal_row_requires_its_exact_lease_and_receipt
pub fn revive_terminal_receipt_matches(row: &Document, replay: &Document, mutation: &Document) -> bool {
    use crate::work_schema::settled_rollback::rules::receipt_integer;

    let expected = || {
        let terminal = replay.get_document("op_terminal_result").ok()?;
        let fields = mutation.get_document("$set").ok()?;
        Some(ReviveTerminalBinding {
            sandbox: replay.get_str("_id").ok()?,
            operation: replay.get_str("op_lease.op_id").ok()?,
            kind: replay.get_str("op_lease.op_kind").ok()?,
            lease_fence: replay.get_i64("op_lease.op_fence").ok()?,
            receipt_fence: terminal.get_i64("op_fence").ok()?,
            fingerprint: terminal.get_str("sha256").ok()?,
            status: fields.get_str("status").ok()?,
            phase: fields.get_str("op_committed_phase").ok()?,
        })
    };
    let lease = row.get_document("op_lease").ok();
    let terminal = row.get_document("op_terminal_result").ok();
    let fence = |document: &Document| {
        receipt_integer(document.get_i64("op_fence").ok(), document.get_i32("op_fence").ok())
    };
    revive_terminal_commit_matches(
        expected(),
        ReviveTerminalWitness {
            sandbox: row.get_str("_id").ok(),
            operation: lease.and_then(|lease| lease.get_str("op_id").ok()),
            kind: lease.and_then(|lease| lease.get_str("op_kind").ok()),
            lease_fence: lease.and_then(fence),
            receipt_fence: terminal.and_then(fence),
            fingerprint: terminal.and_then(|terminal| terminal.get_str("sha256").ok()),
            receipt_fields: terminal.map_or(0, |terminal| terminal.len()),
            status: row.get_str("status").ok(),
            record_status: row.get_document("record").ok().and_then(|record| record.get_str("status").ok()),
            committed_phase: row.get_str("op_committed_phase").ok(),
            lease_phase: lease.and_then(|lease| lease.get_str("phase").ok()),
        },
    )
}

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
    // formal: blocked — Read the optional BSON renewal and compare its generation before calculating scope. | BSON and Sandbox aggregates | Decided by retained_provider_readback::rules::revive_credential_generation_matches and rules::retained_text. | retained_provider_readback::revive_credential_generation_requires_the_exact_successor
    pub fn admitted(row: &Document, sandbox: &Sandbox) -> Result<Option<u64>, SandboxStoreError> {
        let Some(value) = row
            .get("op_revive_credential_renewal")
            .filter(|value| *value != &Bson::Null)
        else {
            return Ok(None);
        };
        let renewal: Self = bson::deserialize_from_bson(value.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if !revive_credential_generation_matches(
            sandbox.credential.key_generation,
            renewal.generation,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        retained_text(
            Some(&renewal.scope_sha256),
            &Self::scope_fingerprint(sandbox)?,
        )
        .map_err(|()| SandboxStoreError::Conflict)?;
        Ok(Some(renewal.generation))
    }

    // formal: blocked — Name the successor of the stored generation, then digest the scope. | profile serializer and Sandbox aggregates without a verified export | Decided by retained_provider_readback::rules::next_credential_generation. | retained_provider_readback::a_renewal_names_the_exact_successor_generation
    pub fn for_next_generation(sandbox: &Sandbox) -> Result<Self, SandboxStoreError> {
        Ok(Self {
            generation: next_credential_generation(sandbox.credential.key_generation)
                .ok_or(SandboxStoreError::Conflict)?,
            scope_sha256: Self::scope_fingerprint(sandbox)?,
        })
    }

    // formal: blocked — Encode the existing domain scope tuple. | Profile serializer and Sandbox aggregates | The profile digest takes no decision. | retained_provider_readback::revive_credential_generation_requires_the_exact_successor
    fn scope_fingerprint(sandbox: &Sandbox) -> Result<String, SandboxStoreError> {
        let credential = &sandbox.credential;
        layer2_core::profiles::content_digest(&(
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
// formal: blocked — Decode the evidence of the selected path in its original order. | BSON and Sandbox aggregates without a verified export | Decided by retained_provider_readback::rules::loss_rollback_path, retained_provider_readback::rules::loss_rollback_evidence, retained_provider_readback::rules::unlaunched_loss_rollback_matches and retained_provider_readback::rules::dispatched_loss_rollback_matches. | retained_provider_readback::settled_loss_rollback_preserves_evidence_paths
pub fn settled_loss_rollback(sandbox: &Sandbox, row: &Document) -> Result<bool, SandboxStoreError> {
    let dispatch = row.get("op_revive_dispatch");
    let permit = row.get("op_runtime_transition_permit");
    let path = loss_rollback_path(
        row.get_str("op_committed_phase").ok(),
        row.get_str("op_revive_rollback_sha256").ok(),
        dispatch.is_some(),
        permit.is_some(),
        row.contains_key("op_revive_rollback_suspend_permit"),
    );
    let source = sandbox.lifecycle.suspended_runtime.as_deref();
    let home = sandbox.retained_home_recovery();
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    match loss_rollback_evidence(path, source, home, dispatch, permit) {
        LossRollbackEvidence::Incomplete => Ok(false),
        LossRollbackEvidence::Unlaunched { source, home } => {
            Ok(unlaunched_loss_rollback_matches(&UnlaunchedLossRollback {
                cause: row.get_str("op_rollback_cause").ok(),
                stored_image: row.get_str("runtime_image").ok(),
                source_image: &source.runtime_version,
                source_generation: source.provision_generation,
                home_generation: home.source_generation,
                high_water: generation,
            }))
        }
        LossRollbackEvidence::Dispatched {
            source,
            home,
            dispatch,
            permit,
        } => {
            let corrupt = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
            let dispatch = decode_revive_dispatch(dispatch).map_err(corrupt)?;
            let permit: RuntimeTransitionPermit =
                bson::deserialize_from_bson(permit.clone()).map_err(corrupt)?;
            Ok(dispatched_loss_rollback_matches(&DispatchedLossRollback {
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
            }))
        }
    }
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
// formal: blocked — Qualify the decoded runtime binding with the original BSON image rule. | Sandbox and BSON | Decided by rules::retained_text. | retained_provider_readback::retained_runtime_image_is_an_exact_bson_string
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

/// Return the Pause source only when the durable Home and runtime match the request.
// formal: blocked — Read the retained Home before matching the retained runtime. | BSON and Sandbox aggregates without a verified export | Decided by cma_sandbox_domain::home_recovery::home_recovery_valid and retained_provider_readback::rules::pause_source_authority_matches. | retained_provider_readback::a_pause_source_needs_a_valid_retained_home
pub fn check_pause_provider_source<'a>(
    sandbox: &'a Sandbox,
    row: &Document,
    target: &PauseReplayTarget<'_>,
) -> Result<&'a RuntimeBinding, SandboxStoreError> {
    let source = sandbox
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let home = sandbox
        .retained_home_recovery()
        .ok_or(SandboxStoreError::Conflict)?;
    home.validate_for(sandbox)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let retained = RetainedPauseSource {
        runtime_id: &source.runtime_id,
        boot_id: source.boot_id.as_deref(),
        home_identity: &home.home_identity,
        binding_generation: source.provision_generation,
        generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
        runtime_image: &source.runtime_version,
        stored_image: row.get_str("runtime_image").ok(),
    };
    if !pause_source_authority_matches(&retained, target) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(source)
}

/// Check the retained provider source after reading the exact admitted operation.
// formal: blocked — Read the verified image, the claim and receipt, the Home and the unpublished runtime in this order. | BSON and Sandbox aggregates without a verified export | Decided by retained_provider_readback::rules::retained_text, cma_sandbox_domain::home_recovery::claim_is_retained, cma_sandbox_domain::home_recovery::native_claim_source, cma_sandbox_domain::home_recovery::received_claim_named, retained_provider_readback::rules::revive_source_authority_matches, cma_sandbox_domain::home_recovery::home_recovery_valid and cma_sandbox_domain::home_recovery::unpublished_runtime_stopped. | retained_provider_readback::a_revive_source_needs_a_retained_claim_and_a_valid_home
pub fn check_revive_provider_source(
    sandbox: &Sandbox,
    row: &Document,
    requested: &ReviveAllocation<'_>,
) -> Result<(), SandboxStoreError> {
    let source = verified_revive_source(sandbox, row)?;
    let recovery = sandbox
        .retained_home_recovery()
        .ok_or(SandboxStoreError::Conflict)?;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let native = home
        .receipt
        .as_ref()
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    let claim = home
        .retained_native_claim()
        .ok_or(SandboxStoreError::Conflict)?;
    let retained = RetainedReviveSource {
        allocation_id: sandbox.id.as_str(),
        runtime_present: sandbox.runtime.is_some(),
        generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
        binding_generation: source.provision_generation,
        home_source_generation: recovery.source_generation,
        claim: ProviderClaimVersion {
            uid: &claim.uid,
            resource_version: &claim.resource_version,
        },
        controller_uid: &native.sandbox_uid,
    };
    if !revive_source_authority_matches(&retained, requested) {
        return Err(SandboxStoreError::Conflict);
    }
    recovery
        .validate_for(sandbox)
        .map_err(|_| SandboxStoreError::Conflict)?;
    sandbox
        .require_unpublished_runtime_quiescence()
        .map_err(|_| SandboxStoreError::Conflict)?;
    Ok(())
}

/// Check decoded and proposed permits with the same retained identity rule.
// formal: core — Apply provider_permit_view to the actual permit and require the original provider identity. | retained_provider_readback::rules::provider_permit_matches
pub fn check_provider_permit(
    permit: &RuntimeTransitionPermit,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<(), SandboxStoreError> {
    let observed = provider_permit_view(permit);
    if !provider_permit_matches(&observed, expected) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Check the exact permit and stored effect slots immediately before Resume.
// formal: core — Qualify the decoded permit against the held provider and outgoing request, with both slots of the same row empty. | BSON permit decoder | The decoder preserves the missing and malformed row errors. | retained_provider_readback::rules::fresh_revive_resume
pub fn check_revive_resume_slot(
    row: &Document,
    expected: &ExpectedProviderPermit<'_>,
    outgoing: &RuntimeTransitionPermit,
) -> Result<(), SandboxStoreError> {
    let stored = decode_forward_provider_permit(row)?;
    if !rules::fresh_revive_resume(
        &provider_permit_view(&stored),
        expected,
        &provider_permit_view(outgoing),
        row.contains_key("op_revive_dispatch"),
        row.contains_key("op_revive_rollback_suspend_permit"),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Decode the forward permit and qualify it for the original provider effect.
// formal: blocked — Preserve BSON shape and typed decode errors before the verified identity check. | BSON | Decided by retained_provider_readback::rules::provider_permit_matches. | retained_provider_readback::retained_forward_permit_binds_provider_authority
pub fn read_forward_provider_permit(
    row: &Document,
    expected: &ExpectedProviderPermit<'_>,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let permit = decode_forward_provider_permit(row)?;
    check_provider_permit(&permit, expected)?;
    Ok(permit)
}

// formal: no decision — Pass the exact document read and decoder to cma_core_store::retained_provider_readback::source_rules::decode_forward_permit_observation. | BSON and Serde codecs | Native case retained_provider_readback::fresh_revive_resume_requires_the_same_provider_version_and_empty_dispatch
fn decode_forward_provider_permit(row: &Document) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    source_rules::decode_forward_permit_observation(
        row.get_document("op_runtime_transition_permit"),
        SandboxStoreError::Conflict,
        |document| bson::deserialize_from_document(document.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string())),
    )
}
