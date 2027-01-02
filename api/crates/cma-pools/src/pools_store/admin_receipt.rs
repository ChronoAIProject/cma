//! The accepted and settled warm pool operator receipts stored in operation claims.

use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document},
    ClientSession, Collection,
};
use serde::Serialize;

use super::{
    admin_receipt_policy::pool_admin_receipt_expires_at, target_bson::AdminSettledOutcome,
};

/// Values captured from the accepted operator request.
pub struct PoolAdminReceiptInput<'a> {
    pub id: &'a Document,
    pub schema_version: i64,
    pub op_id: &'a str,
    pub fingerprint: &'a [u8; 32],
    pub payload_digest: &'a str,
    pub pool_id: &'a str,
    pub now_ms: i64,
}

/// The selected target and the optional predecessor disabled by that selection.
pub struct PoolAdminSelectedReceipt {
    pub target: Document,
    pub disabled: Option<Document>,
}

/// Failure to encode or persist a pool operator receipt.
#[derive(Debug, thiserror::Error)]
pub enum PoolAdminReceiptError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool operator receipt field {0}")]
    Invalid(&'static str),
}

/// Durable receipt identifier for one operator's route and client key.
// formal: blocked — Keep all three original inputs to the receipt identity. | cma_types::operation_keys::DeterministicKeyTree and mongodb::bson::Document | The existing ingress_scope_key is applied to the same three supplied strings. | admin_receipt_commits_once_under_the_exact_scoped_key
pub fn pool_admin_receipt_id(subject: &str, route: &str, idempotency_key: &str) -> Document {
    let scope_key = DeterministicKeyTree::ingress_scope_key(subject, route, idempotency_key);
    doc! {
        "subject": subject,
        "operation": route,
        "key": scope_key,
    }
}

/// Records the accepted operator request and its already encoded selection.
// formal: blocked — Build the accepted receipt, including the supplied selection only when present. | mongodb::bson::Document | The selected receipt is admitted by pool_admin_receipt_selection and the fields retain their original order and width. | admin_receipt::accepted_pool_receipt_preserves_the_selection_and_predecessor
pub fn encode_accepted_pool_admin_receipt(
    input: PoolAdminReceiptInput<'_>,
    selection: Option<PoolAdminSelectedReceipt>,
) -> Document {
    let mut claim = doc! {
        "_id": input.id.clone(),
        "document_schema_version": input.schema_version,
        "claim_id": input.op_id,
        "fingerprint": Binary {
            subtype: BinarySubtype::Generic,
            bytes: input.fingerprint.to_vec(),
        },
        "payload_digest": input.payload_digest,
        "outcome": Bson::Null,
        "recovery_required": false,
        "expires_at": Bson::Null,
        "pool_id": input.pool_id,
        "admin_state": "accepted",
        "created_at_ms": input.now_ms,
    };
    if let Some(selection) = selection {
        claim.insert("selected_target", selection.target);
        if let Some(disabled) = selection.disabled {
            claim.insert("disabled_pool", disabled);
        }
    }
    claim
}

#[derive(Serialize)]
#[serde(rename = "AdminSettledOutcome")]
struct SettledPoolAdminReceiptWire<'a> {
    pool_id: &'a str,
    status_code: u16,
    status: &'static str,
    target_replicas: u32,
    settled_at_ms: i64,
}

/// Records the final JSON receipt and its original expiry.
// formal: blocked — Keep the original JSON fields, operator receipt state, expiry and optional supersession key. | serde_json and mongodb::bson::Document | WarmPoolStatus::as_str retains the original status label and pool_admin_receipt_expires_at fixes the deadline. | admin_receipt::settled_pool_receipt_preserves_the_exact_response_and_expiry
pub fn encode_settled_pool_admin_receipt(
    outcome: &AdminSettledOutcome,
    now_ms: i64,
    superseded_by: Option<&str>,
) -> Result<Document, PoolAdminReceiptError> {
    let bytes = serde_json::to_vec(&SettledPoolAdminReceiptWire {
        pool_id: &outcome.pool_id,
        status_code: outcome.status_code,
        status: outcome.status.as_str(),
        target_replicas: outcome.target_replicas,
        settled_at_ms: outcome.settled_at_ms,
    })
    .map_err(|_| PoolAdminReceiptError::Invalid("settled_outcome_json"))?;
    let expires_at = DateTime::from_millis(pool_admin_receipt_expires_at(now_ms));
    let mut settled = doc! {
        "outcome": Binary { subtype: BinarySubtype::Generic, bytes },
        "admin_state": "settled",
        "expires_at": expires_at,
    };
    if let Some(op) = superseded_by {
        settled.insert("superseded_by", op);
    }
    Ok(settled)
}

/// Insert the accepted receipt in the application transaction.
// formal: blocked — Store the accepted receipt supplied by the operator transaction. | mongodb::ClientSession and BSON | encode_accepted_pool_admin_receipt renders the same fields in that session. | admin_receipt_commits_once_under_the_exact_scoped_key
pub async fn insert_pool_admin_receipt(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    input: PoolAdminReceiptInput<'_>,
    selection: Option<PoolAdminSelectedReceipt>,
) -> mongodb::error::Result<()> {
    operation_claims
        .insert_one(encode_accepted_pool_admin_receipt(input, selection))
        .session(tx)
        .await?;
    Ok(())
}

/// Settle only the original accepted receipt whose outcome is still absent.
// formal: blocked — Publish the first settled receipt in the supplied session. | mongodb::ClientSession, BSON and serde_json | Both the scoped key and absence of an outcome must match the same row. pool_admin_receipt_expires_at fixes its expiry. | admin_receipt_commits_once_under_the_exact_scoped_key
pub async fn settle_pool_admin_receipt(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    key: &crate::AdminOpSettlementKey,
    outcome: &AdminSettledOutcome,
    now_ms: i64,
    superseded_by: Option<&str>,
) -> Result<(), PoolAdminReceiptError> {
    let id_doc = pool_admin_receipt_id(&key.subject, &key.route, &key.idempotency_key);
    let settled = encode_settled_pool_admin_receipt(outcome, now_ms, superseded_by)?;
    operation_claims
        .update_one(
            doc! { "_id": id_doc, "outcome": Bson::Null },
            doc! { "$set": settled },
        )
        .session(tx)
        .await?;
    Ok(())
}
