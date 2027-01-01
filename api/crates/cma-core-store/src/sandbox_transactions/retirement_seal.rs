//! The shared request and durable receipt of the Sandbox retirement transaction.

use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, SandboxStatus},
    store::SandboxStoreError,
    Sandbox,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, SessionCursor,
};

use serde::de::DeserializeOwned;

use super::ApplyError;
use crate::guarded::{transition_with_fence, GuardedWriteError};

pub mod rules;

pub use cma_sandbox_domain::retirement_seal::{
    RetireAdmission, RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    RetirementReceipt,
};

use cma_sandbox_domain::outbox_debt::ExpectedDebtGroups;
use rules::{
    retirement_credential_debt_route, retirement_supplement_contains, retirement_supplement_key,
    RetirementCredentialDebtRoute, RetirementDebtIdentity,
};
use rules::{
    retirement_origin_fence, retirement_pool_claim_key, retirement_publication_write,
    retirement_seal_retained, retirement_signed_revision, retirement_write_key,
    InvalidRetirementFence, RetirementPublicationWrite, RetirementSealIdentity,
    StoredRetirementFence,
};

/// Read the original admitted fence using the exact persisted retirement lease shape.
// formal: blocked — Decode the originating fence and preserve the stored BSON refusal. | MongoDB BSON document and integral conversion error | Decided by sandbox_transactions::retirement_seal::rules::retirement_origin_fence. | retirement_seal::only_an_absent_origin_uses_the_current_fence
pub fn decode_retirement_origin_fence(row: &Document, current: u64) -> Result<u64, ApplyError> {
    let stored = match row
        .get_document("op_lease")
        .map_err(retirement_corrupt)?
        .get("admitted_fence")
    {
        None => StoredRetirementFence::Absent,
        Some(Bson::Int64(fence)) => StoredRetirementFence::Integer(*fence),
        Some(Bson::Int32(fence)) => StoredRetirementFence::Integer(i64::from(*fence)),
        Some(_) => StoredRetirementFence::Other,
    };
    match retirement_origin_fence(stored, current) {
        Ok(fence) => Ok(fence),
        Err(InvalidRetirementFence::Negative(value)) => {
            u64::try_from(value).map_err(retirement_corrupt)
        }
        Err(InvalidRetirementFence::Other) => {
            Err(retirement_corrupt("retirement admission fence is invalid"))
        }
    }
}

// formal: no decision — Retain the original error message as a corrupt record.
fn retirement_corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub struct RetirementParent {
    pub status: SandboxStatus,
    pub revision: i64,
    pub lease: Option<ActiveOpLease>,
    pub row: Document,
    pub aggregate: Sandbox,
}

// formal: blocked — Read the same Sandbox and persisted owner, using the caller session. | MongoDB ClientSession and application Sandbox decoder | The read delegates decoding to decode_retirement_parent and preserves driver failure. | retirement_seal::retirement_parent_driver_error_does_not_decode_a_row
pub async fn read_retirement_parent(
    parents: &Collection<Document>,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<Option<RetirementParent>, ApplyError> {
    let row = parents
        .find_one(doc! { "_id": sandbox_id.as_str(), "owner": owner.as_str() })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    row.map(|row| decode_retirement_parent(row, decode))
        .transpose()
}

// formal: blocked — Decode the application aggregate, then preserve the stored status, revision and lease in decoder order. | BSON and application Sandbox decoder | A BSON null lease is absent and all other values use the original lease codec. | retirement_seal::retirement_parent_keeps_the_original_decoder_refusal
pub fn decode_retirement_parent(
    row: Document,
    decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<RetirementParent, ApplyError> {
    let aggregate = decode(&row).map_err(ApplyError::Domain)?;
    let status = row
        .get("status")
        .ok_or_else(|| retirement_corrupt("missing status"))?;
    Ok(RetirementParent {
        status: mongodb::bson::deserialize_from_bson(status.clone()).map_err(retirement_corrupt)?,
        revision: row.get_i64("revision").map_err(retirement_corrupt)?,
        lease: row
            .get("op_lease")
            .filter(|value| **value != Bson::Null)
            .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
            .transpose()
            .map_err(retirement_corrupt)?,
        row,
        aggregate,
    })
}

// formal: core — Advance the two stored revision mirrors exactly once. | sandbox_transactions::retirement_seal::rules::retirement_signed_revision
pub fn retirement_status_fields(
    previous: i64,
    status: SandboxStatus,
    at: &str,
) -> Result<Document, ApplyError> {
    let revision = retirement_signed_revision(previous)
        .ok_or_else(|| retirement_corrupt("retirement revision overflow"))?;
    Ok(doc! {
        "status": status.as_str(),
        "record.status": status.as_str(),
        "revision": revision,
        "record.revision": revision,
        "updated_at": at,
        "record.updated_at": at,
    })
}

/// Read pool cleanup debts in the original caller's transaction.
// formal: core — Select the original Sandbox, owner and pool-cleanup kind before reading on the caller session. | sandbox_transactions::retirement_seal::rules::retirement_pool_claim_key
pub async fn read_retirement_pool_claims(
    debts: &Collection<Document>,
    session: &mut ClientSession,
    sandbox: &SandboxId,
    owner: &SubjectId,
) -> Result<SessionCursor<Document>, ApplyError> {
    let (sandbox, owner, kind) = retirement_pool_claim_key(sandbox.as_str(), owner.as_str());
    debts
        .find(doc! { "sandbox_id": sandbox, "owner_id": owner, "kind": kind.as_str() })
        .session(session)
        .await
        .map_err(ApplyError::Driver)
}

/// Apply the terminal mutation on the held Retiring row and select whether to record its event.
// formal: core — Submit the mutation at the requested Sandbox and write fence, then classify the driver's guarded result. | MongoDB guarded write | retirement_write_key binds identity and Retiring status in the write. | sandbox_transactions::retirement_seal::rules::retirement_publication_write
pub async fn write_retirement_publication(
    parents: &Collection<Document>,
    session: &mut ClientSession,
    sandbox: &SandboxId,
    write_fence: u64,
    mutation: Document,
) -> Result<RetirementPublicationWrite, GuardedWriteError> {
    let (sandbox, fence, from) = retirement_write_key(sandbox.as_str(), write_fence);
    let observed =
        transition_with_fence(parents, session, sandbox, fence, from.as_str(), mutation).await?;
    Ok(retirement_publication_write(observed))
}

/// Decode a sealed retirement and validate its original debt inventory after checking custody.
// formal: blocked — Retain the receipt and its inventory only for the admitted parent and operation. | BSON receipt and debt codecs | Decided by sandbox_transactions::retirement_seal::rules::retirement_seal_retained. The origin is read only for the own parent. | retirement_seal::stored_seal_checks_lineage_before_origin_and_expected_debts
pub fn read_retirement_seal<D: DeserializeOwned>(
    row: &Document,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    lease: &ActiveOpLease,
    validate_debts: impl FnOnce(&RetirementReceipt, &D) -> Result<(), ApplyError>,
) -> Result<(RetirementReceipt, D), ApplyError> {
    let receipt = row
        .get_document("retirement_seal")
        .and_then(|seal| seal.get_document("receipt"))
        .map_err(retirement_corrupt)?;
    let debts = row
        .get_document("retirement_expected_debt_groups")
        .map_err(retirement_corrupt)?;
    let receipt: RetirementReceipt =
        mongodb::bson::deserialize_from_document(receipt.clone()).map_err(retirement_corrupt)?;
    let debts =
        mongodb::bson::deserialize_from_document(debts.clone()).map_err(retirement_corrupt)?;
    let sealed = RetirementSealIdentity {
        sandbox: receipt.sandbox_id.as_str(),
        owner: receipt.owner.as_str(),
        operation: &receipt.op_id,
        fence: receipt.op_fence,
    };
    let parent = RetirementSealIdentity {
        sandbox: sandbox_id.as_str(),
        owner: owner.as_str(),
        operation: &lease.op_id,
        fence: lease.op_fence,
    };
    if !retirement_seal_retained(
        sealed,
        parent,
        lease.op_kind,
        || decode_retirement_origin_fence(row, lease.op_fence),
        row.get_bool("owner_slot_released").ok(),
    )? {
        return Err(retirement_corrupt("retirement seal lineage disagrees"));
    }
    validate_debts(&receipt, &debts)?;
    Ok((receipt, debts))
}

/// Decode the parent and its lease before reading the seal from the same document.
// formal: blocked — Retain the decoder's refusal, then the lease refusal, then the seal refusal. | BSON and application Sandbox decoder | Decided by read_retirement_seal and its retirement_seal_retained rule. | retirement_seal::a_snapshot_checks_its_parent_before_the_lease_and_seal
pub fn read_retirement_snapshot<D: DeserializeOwned>(
    row: &Document,
    decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    validate_debts: impl FnOnce(&RetirementReceipt, &D, u64) -> Result<(), ApplyError>,
) -> Result<(Sandbox, ActiveOpLease, RetirementReceipt, D), SandboxStoreError> {
    let sandbox = decode(row)?;
    let invalid = || SandboxStoreError::Corrupt("invalid retirement lease".into());
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease").map_err(|_| invalid())?.clone(),
    )
    .map_err(|_| invalid())?;
    let (receipt, debts) = read_retirement_seal(
        row,
        &sandbox.id,
        &sandbox.owner,
        &lease,
        |receipt, debts| validate_debts(receipt, debts, lease.op_fence),
    )
    .map_err(|error| match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
    })?;
    Ok((sandbox, lease, receipt, debts))
}

/// Read supplemental credentials only when the sealed group does not own the
/// debt and the recorded origin is the same retirement.
// formal: blocked — Read the exact BSON supplement only for the selected route. | BSON array | Decided by sandbox_transactions::retirement_seal::rules::retirement_credential_debt_route and sandbox_transactions::retirement_seal::rules::retirement_supplement_contains. | retirement_seal::retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin
pub fn authorizes_retirement_credential(
    row: &Document,
    groups: &ExpectedDebtGroups,
    receipt: &RetirementReceipt,
    candidate: RetirementDebtIdentity<'_>,
    origin: Option<RetirementSealIdentity<'_>>,
) -> bool {
    let sealed = RetirementSealIdentity {
        sandbox: receipt.sandbox_id.as_str(),
        owner: receipt.owner.as_str(),
        operation: &receipt.op_id,
        fence: receipt.op_fence,
    };
    match retirement_credential_debt_route(groups, candidate, sealed, origin) {
        RetirementCredentialDebtRoute::Expected => true,
        RetirementCredentialDebtRoute::Refuse => false,
        RetirementCredentialDebtRoute::ReadSupplement => row
            .get_array("retirement_credential_supplement_keys")
            .is_ok_and(|keys| {
                retirement_supplement_contains(keys, |key| {
                    retirement_supplement_key(key.as_str(), candidate.key)
                })
            }),
    }
}
