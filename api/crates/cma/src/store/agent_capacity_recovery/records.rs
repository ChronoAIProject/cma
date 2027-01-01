//! Bounded work carrier; the existing S4 Publication is completion authority.
use cma_core_store::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_capacity_recovery::{
        carrier_envelope::{
            recovery_carrier_format_matches, recovery_carrier_identity_matches,
            recovery_carrier_size_fits, CARRIER_FORMAT_VERSION,
        },
        carrier_replace::{recovery_carrier_can_replace, CarrierPosition},
        original_open::{
            recovery_numbered_open_required, recovery_original_open_matches, RetainedOpenFields,
        },
        result_rules::{recovery_identity_matches, RecoveryIdentity},
    },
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

use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::transaction_scope::TransactionScope, durability::majority_collection,
    sandbox_mongo::MongoSandboxStore,
};

pub(in crate::store) const COLLECTION: &str = "agent_capacity_recovery_work";

mod result;
mod shape;
pub(in crate::store) use result::ResultBinding;
pub(super) use result::{publication_values, result_phase};
#[cfg(test)]
pub(in crate::store) mod test_support;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::store) struct StoredRecovery {
    pub work: RecoveryWork,
    pub result: ResultBinding,
}

impl StoredRecovery {
    pub(in crate::store) fn new(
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

pub(in crate::store) async fn read(
    store: &MongoSandboxStore,
    key: &str,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<StoredRecovery>, TransactionLogError> {
    let row = scope
        .find_one(&collection(store), doc! {"_id": key})
        .await
        .map_err(TransactionLogError::Driver)?;
    row.map(|value| decode(value, current))
        .transpose()
        .map_err(Into::into)
}

// The frozen format-2 carrier retains four Open fields. The immutable
// publication fingerprints the complete receipt, including numbered startup.
fn retained_open(open: &OriginalOpenReceipt) -> OriginalOpenReceipt {
    OriginalOpenReceipt::new(
        open.operation_id.clone(),
        open.request_sha256.clone(),
        open.completed_at.clone(),
    )
}

// formal: blocked — Validate the format-2 carrier and restore only the captured Original Open receipt. | BSON | Core Store proves the carrier size, format and Original Open rules. This function decodes the document between those checks. | store::agent_capacity_recovery::records::tests::startup::numbered_open_roundtrips_the_exact_publication_through_the_frozen_carrier
fn decode(document: Document, current: &Agent) -> Result<StoredRecovery, SandboxStoreError> {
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

// formal: no decision — Borrow the exact retained Open receipt values.
fn open_fields(receipt: &OriginalOpenReceipt) -> RetainedOpenFields<'_> {
    RetainedOpenFields {
        effect_key: &receipt.operation_id,
        request_digest: &receipt.request_sha256,
        completed_at: &receipt.completed_at,
    }
}

pub(in crate::store) fn collection(store: &MongoSandboxStore) -> Collection<Document> {
    majority_collection(
        &store.client.database(&store.agents.namespace().db),
        COLLECTION,
    )
}

pub(in crate::store) async fn insert(
    store: &MongoSandboxStore,
    work: &StoredRecovery,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let row = encode(work)?;
    scope
        .insert_one(&collection(store), row)
        .await
        .map_err(|error| {
            if crate::store::sandbox_mongo::is_duplicate_key(&error) {
                TransactionLogError::Domain(SandboxStoreError::Conflict)
            } else {
                TransactionLogError::Driver(error)
            }
        })?;
    Ok(())
}

// formal: blocked — Bound the exact BSON bytes after producing and validating the retained carrier. | BSON | Core Store proves recovery_carrier_size_fits. This function validates the result, encodes the document and measures its bytes. | store::agent_capacity_recovery::records::tests::startup::numbered_open_roundtrips_the_exact_publication_through_the_frozen_carrier
fn encode(stored: &StoredRecovery) -> Result<Document, SandboxStoreError> {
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

fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("capacity recovery work is invalid".into())
}

/// Replace only the exact prior carrier, in the same transaction as S4's sole
/// Agent CAS/publication. A successful carrier update alone grants no authority.
// formal: blocked — Check the original carrier authority and next coordinates before the same-session replacement. | MongoDB driver | Core Store proves recovery_carrier_can_replace. This function sends the filtered replacement in the caller transaction and requires one match. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::records::capacity_carrier_insert_and_replace_obey_commit_abort_and_exact_cas
pub(in crate::store) async fn replace(
    store: &MongoSandboxStore,
    current: &StoredRecovery,
    next: &StoredRecovery,
    scope: &mut TransactionScope<'_>,
) -> Result<(), TransactionLogError> {
    let filter = encode(current)?;
    // Classify changes to immutable identity or the expected revision as CAS
    // conflicts before validating the proposed row's dependent fields. For
    // example, changing requested_at can also invalidate ready_at; it must
    // never bypass the original-request conflict boundary.
    if current.work.request != next.work.request
        || current.work.target != next.work.target
        || !recovery_carrier_can_replace(carrier_position(current), carrier_position(next))
    {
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

// formal: no decision — Project the original carrier revisions and through-sequence.
fn carrier_position(stored: &StoredRecovery) -> CarrierPosition {
    CarrierPosition {
        work_revision: stored.work.revision,
        agent_revision: stored.result.agent_revision,
        through_sequence: stored.result.through_seq,
    }
}
