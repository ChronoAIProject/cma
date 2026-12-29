//! Read-only validation of final retirement receipts written by the retired bridge.
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::{lifecycle::SandboxStatus, Sandbox};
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
pub fn validate_document(document: &Document, sandbox: &Sandbox) -> Result<(), ()> {
    let Some(value) = document.get("channel_retirement_finalization") else {
        return if document.contains_key("channel_history_seal") {
            Err(())
        } else {
            Ok(())
        };
    };
    let receipt: Receipt = mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| ())?;
    let record = document.get_document("record").map_err(|_| ())?;
    let work = record.get_document("work").map_err(|_| ())?;
    // The seal predates the current lifecycle model. Verify its original BSON
    // record directly so model changes cannot alter the input to a retained seal.
    let sealed_sandbox: serde_json::Value =
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|_| ())?;
    if receipt.schema_version != 1
        || receipt.history.policy.allocation_id != receipt.allocation_id
        || receipt.history.sandbox_id != sandbox.id.as_str()
        || receipt.history.sandbox_created_at != sandbox.created_at
        || receipt.sandbox_sha256
            != content_digest(&("channel-retirement-finalization-v1", sealed_sandbox))
                .map_err(|_| ())?
        || document.get_str("status").ok() != Some(SandboxStatus::Retired.as_str())
        || sandbox.retired_at.as_ref() != Some(&receipt.retired_at)
        || receipt.history.sealed_at != receipt.retired_at
        || sandbox.purge_after.is_some()
        || sandbox.runtime.is_some()
        || sandbox.lifecycle.home.is_some()
        || work
            .get_document("step")
            .and_then(|step| step.get_str("kind"))
            .ok()
            != Some("none")
        || !matches!(work.get("lease"), None | Some(Bson::Null))
        || sandbox.credential.current.is_some()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
        || [
            &receipt.provider_finality_sha256,
            &receipt.retirement_state_sha256,
            &receipt.storage_audit_sha256,
        ]
        .iter()
        .any(|v| {
            v.len() != 64
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        || document
            .get_str("channel_retirement_finalization_sha256")
            .ok()
            != Some(
                content_digest(&("channel-retirement-finalization-v1", &receipt))
                    .map_err(|_| ())?
                    .as_str(),
            )
        || document.get_str("channel_history_seal").ok()
            != Some(
                content_digest(&("channel-retained-history-seal-v1", &receipt.history))
                    .map_err(|_| ())?
                    .as_str(),
            )
    {
        return Err(());
    }
    Ok(())
}
