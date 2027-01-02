//! Same-epoch renewal of the live Active receiver grant.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    error::{ErrorKind, WriteFailure},
    Collection,
};
use std::future::Future;

use crate::work_schema::numbered_phase::exact_integer;

pub mod rules;
pub use rules::ACTIVE_RECEIVER_GRANT_MS;
use rules::{
    expiry_terms, receiver_epoch, receiver_revision_fields, receiver_write,
    renew_readback_proves_applied, renewal_deadline, ExpiryTerm, ReceiverEpoch, ReceiverRenewal,
    ReceiverWrite, RenewalFailure,
};

#[derive(Debug, serde::Deserialize)]
pub struct ActiveCredentialReceiverGrant {
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub server_now_ms: i64,
    pub expires_at_ms: i64,
}

/// Extend the existing grant. Read back an uncertain write through the caller's majority reader.
// formal: core — Prove the original same-epoch extension. | MongoDB driver and live grant | Keep statement order and same-fence readback. Also decided by work_schema::active_receiver_renewal::rules::receiver_write, work_schema::active_receiver_renewal::rules::renew_readback_proves_applied. | work_schema::active_receiver_renewal::rules::renewal_deadline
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
    match renewal_after(write.map(|result| result.matched_count)) {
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

// formal: core — Write each term of the new expiry as its server expression. | MongoDB server expression | Every value is passed as stored and the answer is returned unchanged. | work_schema::active_receiver_renewal::rules::expiry_terms
pub fn renewal_update(requested: i64) -> Vec<Document> {
    let written = |term| match term {
        ExpiryTerm::Stored => Bson::from("$active_credential_receiver.expires_at_ms"),
        ExpiryTerm::Requested(requested) => Bson::from(requested),
        ExpiryTerm::ServerNowPlus(interval) => {
            doc! { "$add": [{ "$toLong": "$$NOW" }, interval] }.into()
        }
    };
    let (first, second, third) = expiry_terms(requested);
    vec![doc! { "$set": {
        "active_credential_receiver.expires_at_ms": {
            "$max": [written(first), written(second), written(third)],
        },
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

/// Reporting a loss for a write that did apply is safe. Only an extension proved applied is
/// reported as one.
// formal: core — Decide a renewal by its matched count or by the driver's class of its error. | MongoDB error variants | Name the class of the error for the rule. | work_schema::active_receiver_renewal::rules::receiver_write
pub fn renewal_after(write: mongodb::error::Result<u64>) -> ReceiverRenewal {
    receiver_write(match write {
        Ok(matched) => ReceiverWrite::Matched(matched),
        Err(error) => ReceiverWrite::Failed(match error.kind.as_ref() {
            ErrorKind::Write(WriteFailure::WriteError(_)) => RenewalFailure::WriteError,
            ErrorKind::Command(_) => RenewalFailure::CommandError,
            ErrorKind::ServerSelection { .. } => RenewalFailure::NoServerSelected,
            _ => RenewalFailure::Other,
        }),
    })
}
