//! Same-epoch renewal of the live Active receiver grant.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    error::{ErrorKind, WriteFailure},
    Collection,
};
use std::future::Future;

use crate::work_schema::numbered_phase::exact_integer;

pub mod rules;
pub use rules::ACTIVE_RECEIVER_GRANT_MS;
use rules::{
    receiver_epoch, receiver_revision_fields, receiver_write, renew_readback_proves_applied,
    renewal_deadline, ReceiverEpoch, ReceiverRenewal, ReceiverWrite,
};

#[derive(Debug, serde::Deserialize)]
pub struct ActiveCredentialReceiverGrant {
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub server_now_ms: i64,
    pub expires_at_ms: i64,
}

/// Extend the existing grant. Read back an uncertain write through the caller's majority reader.
// formal: core — Prove the original same-epoch extension. | MongoDB driver and live grant | Keep statement order, same-fence readback and separate definitive refusal. Also decided by work_schema::active_receiver_renewal::rules::receiver_write, work_schema::active_receiver_renewal::rules::renew_readback_proves_applied. | work_schema::active_receiver_renewal::rules::renewal_deadline
pub async fn renew_active_receiver<F>(
    rows: &Collection<Document>,
    filter: Option<Document>,
    epoch: u64,
    read_grant: impl Fn() -> F,
) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError>
where
    F: Future<Output = Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError>>,
{
    let Some(filter) = filter else {
        return Ok(None);
    };
    let Some(incumbent) = read_grant().await? else {
        return Ok(None);
    };
    let requested = renewal_deadline(incumbent.server_now_ms).ok_or(SandboxStoreError::Conflict)?;
    let write = rows.update_one(filter, renewal_update(requested)).await;
    let observed = match write {
        Ok(result) => ReceiverWrite::Matched(result.matched_count),
        Err(error) if refused(&error) => ReceiverWrite::Refused,
        Err(_) => ReceiverWrite::Uncertain,
    };
    match receiver_write(observed) {
        ReceiverRenewal::Applied => Ok(Some(ActiveCredentialReceiverGrant {
            owner_epoch: epoch,
            write_fence: incumbent.write_fence,
            server_now_ms: incumbent.server_now_ms,
            expires_at_ms: requested,
        })),
        ReceiverRenewal::Lost => Ok(None),
        ReceiverRenewal::ReadBack => Ok(read_grant().await?.filter(|current| {
            renew_readback_proves_applied(
                epoch,
                incumbent.write_fence,
                incumbent.expires_at_ms,
                requested,
                current.owner_epoch,
                current.write_fence,
                current.expires_at_ms,
            )
        })),
    }
}

// formal: no decision — Render the original MongoDB server-time maximum with the requested expiry.
pub fn renewal_update(requested: i64) -> Vec<Document> {
    vec![doc! { "$set": {
        "active_credential_receiver.expires_at_ms": { "$max": [
            "$active_credential_receiver.expires_at_ms",
            requested,
            { "$add": [{ "$toLong": "$$NOW" }, ACTIVE_RECEIVER_GRANT_MS] },
        ] },
    } }]
}

/// The exact live grant of `epoch` held by this member on the unchanged
/// Active snapshot: its runtime, credential, fence and (for delivery) revision.
// formal: core — Attach the live epoch and the purpose's exact revision witness. | BSON Document | Render the qualified epoch, retained readback fence and original server expiry match. Also decided by work_schema::active_receiver_renewal::rules::receiver_revision_fields. | work_schema::active_receiver_renewal::rules::receiver_epoch
pub fn live_receiver_filter(
    snapshot: Option<(Document, i64, i64)>,
    member: &str,
    epoch: u64,
    credential_delivery: bool,
) -> Result<Option<Document>, SandboxStoreError> {
    let Some((mut filter, generation, fence)) = snapshot else {
        return Ok(None);
    };
    let epoch = match receiver_epoch(epoch) {
        ReceiverEpoch::Unowned => return Ok(None),
        ReceiverEpoch::Stored(epoch) => epoch,
        ReceiverEpoch::OutOfRange => {
            return Err(SandboxStoreError::Corrupt(
                "Active receiver epoch exceeds the BSON integer range".into(),
            ));
        }
    };
    filter.insert("runtime_generation", generation);
    filter.insert("owner_epoch", epoch);
    filter.insert("active_credential_receiver.epoch", epoch);
    filter.insert("active_credential_receiver.member", member);
    filter.insert("active_credential_receiver.write_fence", fence);
    let revision_match = match receiver_revision_fields(credential_delivery) {
        Some((grant, aggregate)) => doc! { "$eq": [grant, aggregate] },
        None => doc! { "$literal": true },
    };
    filter.insert(
        "$and",
        [doc! { "$expr": { "$and": [
            { "$eq": [{ "$type": "$active_credential_receiver" }, "object"] },
            { "$eq": [{ "$type": "$active_credential_receiver.member" }, "string"] },
            exact_integer("$owner_epoch"),
            exact_integer("$runtime_generation"),
            exact_integer("$active_credential_receiver.epoch"),
            exact_integer("$active_credential_receiver.write_fence"),
            exact_integer("$active_credential_receiver.expires_at_ms"),
            revision_match,
            { "$eq": ["$active_credential_receiver.runtime", "$record.runtime"] },
            { "$eq": ["$active_credential_receiver.lease", { "$ifNull": ["$op_lease", null] }] },
            { "$gt": ["$active_credential_receiver.expires_at_ms", { "$toLong": "$$NOW" }] },
        ] } }],
    );
    Ok(Some(filter))
}

/// A definitive failure, reported as a loss without a readback. Any other
/// error is ambiguous. Reporting a loss for a write that did apply is safe;
/// only an extension proved applied is reported as one.
// formal: core — Classify the original definitive MongoDB write failures. | MongoDB error variants | Use the driver class to select the previously proved lost or readback action. | work_schema::active_receiver_renewal::rules::receiver_write
fn refused(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::Write(WriteFailure::WriteError(_))
            | ErrorKind::Command(_)
            | ErrorKind::ServerSelection { .. }
    )
}
