//! The bounded carrier of recovery work and the exact result that it binds.
//! The publication of the Agent stays the authority on completion.

use super::{
    carrier_envelope::{
        recovery_carrier_format_matches, recovery_carrier_identity_matches,
        recovery_carrier_size_fits, CARRIER_FORMAT_VERSION,
    },
    carrier_replace::{recovery_carrier_replaces, CarrierPosition},
    original_open::{
        recovery_numbered_open_required, recovery_original_open_matches, RetainedOpenFields,
    },
    result_rules::{recovery_identity_matches, RecoveryIdentity},
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    CoreStore,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::{OriginalOpenReceipt, RecoveryWork},
    store::SandboxStoreError,
    Agent, AgentLogEntry,
};
use mongodb::{
    bson::{self, doc, Document},
    Collection,
};
use serde::{Deserialize, Serialize};

mod result;
pub mod shape;
pub use result::{publication_values, result_phase, ResultBinding};

/// One work item with the result that was published beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRecovery {
    pub work: RecoveryWork,
    pub result: ResultBinding,
}

impl StoredRecovery {
    // formal: core — Bind the work to the exact result of its own Agent. | Layer 2 Agent and work | Pass the Agent, the work, its log batch and the time on. | agent_capacity_recovery::result_rules::recovery_identity_matches
    pub fn new(
        agent: &Agent,
        work: RecoveryWork,
        logs: &[AgentLogEntry],
        now: &str,
    ) -> Result<Self, SandboxStoreError> {
        let result = ResultBinding::new(agent, &work, logs, now)?;
        Ok(Self { work, result })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(rename = "_id")]
    id: String,
    format_version: i64,
    agent_id: String,
    work: RecoveryWork,
    result: ResultBinding,
}

// formal: blocked — Construct the fixed corrupt carrier error. | Rust String conversion | The fixed text is copied into the shared error. | recovery_carrier_shape::stored_carrier_keeps_every_field_type_and_refuses_each_other_form
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("capacity recovery work is invalid".into())
}

/// The majority handle of the carrier rows.
// formal: blocked — Hand out the handle of the carrier rows. | MongoDB driver handle | The store builds it from the fixed collection name. | recovery_carrier_store::a_carrier_is_read_and_written_in_the_scope
pub fn collection(store: &CoreStore) -> Collection<Document> {
    store.capacity_recovery_rows()
}

/// Read one carrier in the transaction that also read the current Agent.
// formal: core — Report an absent carrier, or decode it against the current Agent. | MongoDB driver | The scope reads the row with the exact key. | agent_capacity_recovery::original_open::recovery_original_open_matches
pub async fn read(
    store: &CoreStore,
    key: &str,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<StoredRecovery>, TransactionLogError> {
    let row = scope
        .find_one(&collection(store), doc! {"_id": key})
        .await
        .map_err(TransactionLogError::Driver)?;
    match row {
        Some(row) => Ok(Some(decode(row, current)?)),
        None => Ok(None),
    }
}

// The frozen format-2 carrier retains four Open fields. The immutable
// publication fingerprints the complete receipt, including numbered startup.
// formal: blocked — Keep the four stored fields of the Open receipt. | Layer 2 receipt constructor | Copy the operation, the digest and the time. | recovery_carrier::numbered_open_roundtrips_the_exact_publication_through_the_frozen_carrier
fn retained_open(open: &OriginalOpenReceipt) -> OriginalOpenReceipt {
    OriginalOpenReceipt::new(
        open.operation_id.clone(),
        open.request_sha256.clone(),
        open.completed_at.clone(),
    )
}

/// Decode a stored carrier. Only the current Agent can supply a numbered Open receipt.
// formal: core — Validate the format-2 carrier and restore only the captured Original Open receipt. | BSON and Serde decoder | Measure the row and borrow its fields. Also decided by agent_capacity_recovery::carrier_envelope::recovery_carrier_size_fits, agent_capacity_recovery::carrier_envelope::recovery_carrier_format_matches, agent_capacity_recovery::carrier_envelope::recovery_carrier_identity_matches, agent_capacity_recovery::original_open::recovery_numbered_open_required and agent_capacity_recovery::result_rules::recovery_identity_matches. | agent_capacity_recovery::original_open::recovery_original_open_matches
pub fn decode(document: Document, current: &Agent) -> Result<StoredRecovery, SandboxStoreError> {
    let encoded_bytes = bson::serialize_to_vec(&document)
        .map_err(|_| invalid())?
        .len();
    if !recovery_carrier_size_fits(encoded_bytes)
        || !recovery_carrier_format_matches(document.get_i64("format_version").ok())
    {
        return Err(invalid());
    }
    shape::validate(&document)?;
    let mut row: Row = bson::deserialize_from_document(document).map_err(|_| invalid())?;
    let target = &mut row.work.target;
    if recovery_numbered_open_required(
        &target.original_open.operation_id,
        &format!("agent:{}:open:v1", target.agent_id),
    ) {
        // Only the Agent captured in this transaction can supply the missing startup proof.
        let open = current.work.original_open.as_ref().ok_or_else(invalid)?;
        if !recovery_identity_matches(
            RecoveryIdentity {
                agent: current.id.as_str(),
                key: &current.creation_key,
                fingerprint: &current.creation_fingerprint,
            },
            RecoveryIdentity {
                agent: target.agent_id.as_str(),
                key: &target.creation_key,
                fingerprint: &target.creation_fingerprint,
            },
        ) || !recovery_original_open_matches(
            open_fields(open),
            open_fields(&target.original_open),
            current.conversation.conversation_id.as_deref(),
            &target.conversation_id,
        ) {
            return Err(invalid());
        }
        target.original_open.clone_from(open);
    }
    row.work.validate().map_err(|_| invalid())?;
    row.result.validate(&row.work)?;
    let key = row.work.request.key().map_err(|_| invalid())?;
    if !recovery_carrier_identity_matches(
        &row.id,
        &row.agent_id,
        &key,
        row.work.request.agent_id.as_str(),
    ) {
        return Err(invalid());
    }
    Ok(StoredRecovery {
        work: row.work,
        result: row.result,
    })
}

// formal: blocked — Borrow the exact retained Open receipt values. | Layer 2 Open receipt | Each of the three texts is borrowed under its own name. | recovery_carrier::numbered_open_rejects_missing_mismatched_or_forged_current_evidence
fn open_fields(receipt: &OriginalOpenReceipt) -> RetainedOpenFields<'_> {
    RetainedOpenFields {
        effect_key: &receipt.operation_id,
        request_digest: &receipt.request_sha256,
        completed_at: &receipt.completed_at,
    }
}

/// Insert a new carrier. An occupied key is a conflict.
// formal: blocked — Insert the encoded carrier in the transaction of the caller. | MongoDB driver | The driver answers the insert. Decided by cma_kit_mongo::transactions::rules::duplicate_key. | recovery_carrier_store::an_occupied_key_is_a_conflict_and_any_other_error_stays
pub async fn insert(
    store: &CoreStore,
    work: &StoredRecovery,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let row = encode(work)?;
    match scope.insert_one(&collection(store), row).await {
        Ok(_) => Ok(()),
        Err(error) if cma_kit_mongo::transactions::is_duplicate_key(&error) => {
            Err(SandboxStoreError::Conflict.into())
        }
        Err(error) => Err(TransactionLogError::Driver(error)),
    }
}

/// Encode a carrier within its frozen shape and size.
// formal: core — Bound the exact BSON bytes after producing and validating the retained carrier. | BSON and Serde encoder | Measure the encoded row. | agent_capacity_recovery::carrier_envelope::recovery_carrier_size_fits
pub fn encode(stored: &StoredRecovery) -> Result<Document, SandboxStoreError> {
    let work = &stored.work;
    stored.result.validate(work)?;
    let key = work.request.key().map_err(|_| invalid())?;
    let mut projected = work.clone();
    projected.target.original_open = retained_open(&work.target.original_open);
    let row = doc! {
        "_id": key, "format_version": CARRIER_FORMAT_VERSION,
        "agent_id": work.request.agent_id.as_str(),
        "work": bson::serialize_to_bson(&projected).map_err(|_| invalid())?,
        "result": bson::serialize_to_bson(&stored.result).map_err(|_| invalid())?,
    };
    shape::validate(&row)?;
    if !recovery_carrier_size_fits(bson::serialize_to_vec(&row).map_err(|_| invalid())?.len()) {
        return Err(invalid());
    }
    Ok(row)
}

/// Replace only the exact prior carrier, in the transaction of the Agent update.
/// A successful carrier update alone grants no authority.
// formal: core — Keep the original request and target, and require the next coordinates before the write. | MongoDB driver and Layer 2 equality | Compare both values and the matched count. Also decided by agent_access_requests::worker_rules::exactly_one_match. | agent_capacity_recovery::carrier_replace::recovery_carrier_replaces
pub async fn replace(
    store: &CoreStore,
    current: &StoredRecovery,
    next: &StoredRecovery,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let filter = encode(current)?;
    // Classify changes to immutable identity or the expected revision as CAS
    // conflicts before validating the proposed row's dependent fields. For
    // example, changing requested_at can also invalidate ready_at; it must
    // never bypass the original-request conflict boundary.
    if !recovery_carrier_replaces(
        current.work.request == next.work.request,
        current.work.target == next.work.target,
        carrier_position(current),
        carrier_position(next),
    ) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let mut encoded = encode(next)?;
    let next = encoded.remove("work").ok_or_else(invalid)?;
    let result = encoded.remove("result").ok_or_else(invalid)?;
    let updated = scope
        .update_one(
            &collection(store),
            filter,
            doc! {"$set": {"work": next, "result": result}},
        )
        .await
        .map_err(TransactionLogError::Driver)?;
    if !exactly_one_match(updated.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}

// formal: blocked — Project the original carrier revisions and through-sequence. | Layer 2 work and the stored result | Each number is copied under its own name. | recovery_carrier_store::a_replacement_keeps_the_original_work
fn carrier_position(stored: &StoredRecovery) -> CarrierPosition {
    CarrierPosition {
        work_revision: stored.work.revision,
        agent_revision: stored.result.agent_revision,
        through_sequence: stored.result.through_seq,
    }
}
