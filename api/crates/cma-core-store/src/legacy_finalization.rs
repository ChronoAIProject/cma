//! Read-only validation of final retirement receipts written by the retired bridge.
use crate::rules::{
    finalization_identity, finalization_presence, finalization_retired, retained_text,
    FinalizationIdentity, RetiredFinalization,
};
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{Bson, Document};
use serde::{Deserialize, Serialize};
mod model;
use model::HistorySeal;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema_version: u16,
    allocation_id: String,
    allocation_operation_id: String,
    sandbox_sha256: String,
    provider_finality_sha256: String,
    retirement_state_sha256: String,
    storage_audit_id: String,
    storage_audit_sha256: String,
    history: HistorySeal,
    retired_at: String,
}

#[allow(clippy::result_unit_err)]
// formal: core — Check retained retirement authority. | BSON, aggregate and digest boundary | Decode the retained record and verify the three digests in their existing order. | rules::finalization_retired
pub fn validate_document(document: &Document, sandbox: &Sandbox) -> Result<(), ()> {
    let value = document.get("channel_retirement_finalization");
    if !finalization_presence(
        value.is_some(),
        document.contains_key("channel_history_seal"),
    )? {
        return Ok(());
    }
    let receipt: Receipt =
        mongodb::bson::deserialize_from_bson(value.ok_or(())?.clone()).map_err(|_| ())?;
    let record = document.get_document("record").map_err(|_| ())?;
    let work = record.get_document("work").map_err(|_| ())?;
    // The seal predates the current lifecycle model. Verify its original BSON
    // record directly so model changes cannot alter the input to a retained seal.
    let sealed_sandbox: serde_json::Value =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| ())?;
    finalization_identity(
        receipt.schema_version,
        FinalizationIdentity {
            allocation: &receipt.allocation_id,
            sandbox: sandbox.id.as_str(),
            created_at: &sandbox.created_at,
        },
        FinalizationIdentity {
            allocation: &receipt.history.policy.allocation_id,
            sandbox: &receipt.history.sandbox_id,
            created_at: &receipt.history.sandbox_created_at,
        },
    )?;
    let sandbox_digest =
        content_digest(&("channel-retirement-finalization-v1", sealed_sandbox)).map_err(|_| ())?;
    retained_text(Some(&receipt.sandbox_sha256), &sandbox_digest)?;
    finalization_retired(RetiredFinalization {
        status: document.get_str("status").ok(),
        retired_at: sandbox.retired_at.as_deref(),
        sealed_at: &receipt.history.sealed_at,
        receipt_at: &receipt.retired_at,
        purge_pending: sandbox.purge_after.is_some(),
        has_runtime: sandbox.runtime.is_some(),
        has_home: sandbox.lifecycle.home.is_some(),
        work_step: work
            .get_document("step")
            .and_then(|step| step.get_str("kind"))
            .ok(),
        has_work_lease: !matches!(work.get("lease"), None | Some(Bson::Null)),
        has_credential: sandbox.credential.current.is_some(),
        has_pending_credential: sandbox.credential.pending.is_some(),
        has_revoke_debt: !sandbox.credential.revoke_debt.is_empty(),
        provider_finality: receipt.provider_finality_sha256.as_bytes(),
        retirement_state: receipt.retirement_state_sha256.as_bytes(),
        storage_audit: receipt.storage_audit_sha256.as_bytes(),
    })?;
    let receipt_digest =
        content_digest(&("channel-retirement-finalization-v1", &receipt)).map_err(|_| ())?;
    retained_text(
        document
            .get_str("channel_retirement_finalization_sha256")
            .ok(),
        &receipt_digest,
    )?;
    let seal_digest =
        content_digest(&("channel-retained-history-seal-v1", &receipt.history)).map_err(|_| ())?;
    retained_text(document.get_str("channel_history_seal").ok(), &seal_digest)
}
