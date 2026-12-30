//! Read-only validation of final retirement receipts written by the retired bridge.
use crate::response_rules::matches_text;
use crate::rules::retirement::{
    lowercase_digest, ordinary_without_receipt, retirement_identity_matches,
    retirement_state_matches, RetiredState, RetirementIdentity,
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

// Proof open — BSON keys, historical Serde decoding and canonical digest calls supply the retained facts.
#[allow(clippy::result_unit_err)]
pub fn validate_document(document: &Document, sandbox: &Sandbox) -> Result<(), ()> {
    let Some(value) = document.get("channel_retirement_finalization") else {
        return ordinary_without_receipt(document.contains_key("channel_history_seal"));
    };
    let receipt: Receipt = mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| ())?;
    let record = document.get_document("record").map_err(|_| ())?;
    let work = record.get_document("work").map_err(|_| ())?;
    // The seal predates the current lifecycle model. Verify its original BSON
    // record directly so model changes cannot alter the input to a retained seal.
    let sealed_sandbox: serde_json::Value =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| ())?;
    if !retirement_identity_matches(RetirementIdentity {
        version: receipt.schema_version,
        allocation: &receipt.allocation_id,
        history_allocation: &receipt.history.policy.allocation_id,
        sandbox: sandbox.id.as_str(),
        history_sandbox: &receipt.history.sandbox_id,
        created_at: &sandbox.created_at,
        history_created_at: &receipt.history.sandbox_created_at,
    }) || receipt.sandbox_sha256
        != content_digest(&("channel-retirement-finalization-v1", sealed_sandbox))
            .map_err(|_| ())?
        || !retirement_state_matches(RetiredState {
            status: document.get_str("status").ok(),
            record_retired_at: sandbox.retired_at.as_deref(),
            receipt_retired_at: &receipt.retired_at,
            sealed_at: &receipt.history.sealed_at,
            purge_scheduled: sandbox.purge_after.is_some(),
            runtime_attached: sandbox.runtime.is_some(),
            home_attached: sandbox.lifecycle.home.is_some(),
            work_step: work
                .get_document("step")
                .and_then(|step| step.get_str("kind"))
                .ok(),
            work_lease_present: !matches!(work.get("lease"), None | Some(Bson::Null)),
            credential_current: sandbox.credential.current.is_some(),
            credential_pending: sandbox.credential.pending.is_some(),
            has_revoke_debt: !sandbox.credential.revoke_debt.is_empty(),
        })
        || !lowercase_digest(&receipt.provider_finality_sha256)
        || !lowercase_digest(&receipt.retirement_state_sha256)
        || !lowercase_digest(&receipt.storage_audit_sha256)
        || !matches_text(
            document
                .get_str("channel_retirement_finalization_sha256")
                .ok(),
            &content_digest(&("channel-retirement-finalization-v1", &receipt)).map_err(|_| ())?,
        )
        || !matches_text(
            document.get_str("channel_history_seal").ok(),
            &content_digest(&("channel-retained-history-seal-v1", &receipt.history))
                .map_err(|_| ())?,
        )
    {
        return Err(());
    }
    Ok(())
}
