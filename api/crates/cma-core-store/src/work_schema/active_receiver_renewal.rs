//! Same-epoch renewal of the live Active receiver grant.
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    error::{ErrorKind, WriteFailure},
    Collection,
};
use std::future::Future;

use crate::{sandbox_storage::signed, work_schema::numbered_phase::exact_integer};

pub const ACTIVE_RECEIVER_GRANT_MS: i64 = 3_000;

#[derive(Debug, serde::Deserialize)]
pub struct ActiveCredentialReceiverGrant {
    pub owner_epoch: u64,
    pub write_fence: u64,
    pub server_now_ms: i64,
    pub expires_at_ms: i64,
}

/// Extend the existing grant. Read back an uncertain write through the caller's majority reader.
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
    let requested = incumbent
        .server_now_ms
        .checked_add(ACTIVE_RECEIVER_GRANT_MS)
        .ok_or(SandboxStoreError::Conflict)?;
    let write = rows
        .update_one(
            filter,
            vec![doc! { "$set": {
                "active_credential_receiver.expires_at_ms": { "$max": [
                    "$active_credential_receiver.expires_at_ms",
                    requested,
                    { "$add": [{ "$toLong": "$$NOW" }, ACTIVE_RECEIVER_GRANT_MS] },
                ] },
            } }],
        )
        .await;
    match write {
        // The live grant now expires no earlier than the request, which
        // is a full grant after the incumbent read.
        Ok(result) if result.matched_count == 1 => Ok(Some(ActiveCredentialReceiverGrant {
            owner_epoch: epoch,
            write_fence: incumbent.write_fence,
            server_now_ms: incumbent.server_now_ms,
            expires_at_ms: requested,
        })),
        Ok(_) => Ok(None),
        Err(error) if refused(&error) => Ok(None),
        Err(_) => Ok(read_grant().await?.filter(|current| {
            current.owner_epoch == epoch
                && current.write_fence == incumbent.write_fence
                && current.expires_at_ms > incumbent.expires_at_ms
                && current.expires_at_ms >= requested
        })),
    }
}

/// The exact live grant of `epoch` held by this member on the unchanged
/// Active snapshot: its runtime, credential, fence and (for delivery) revision.
pub fn live_receiver_filter(
    snapshot: Option<(Document, i64, i64)>,
    member: &str,
    epoch: u64,
    credential_delivery: bool,
) -> Result<Option<Document>, SandboxStoreError> {
    let Some((mut filter, generation, fence)) = snapshot else {
        return Ok(None);
    };
    if epoch == 0 {
        return Ok(None);
    }
    let epoch = signed(epoch, "Active receiver epoch").map_err(SandboxStoreError::Corrupt)?;
    filter.insert("runtime_generation", generation);
    filter.insert("owner_epoch", epoch);
    filter.insert("active_credential_receiver.epoch", epoch);
    filter.insert("active_credential_receiver.member", member);
    filter.insert("active_credential_receiver.write_fence", fence);
    let revision_match = if credential_delivery {
        doc! { "$eq": ["$active_credential_receiver.revision", "$revision"] }
    } else {
        doc! { "$literal": true }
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
fn refused(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::Write(WriteFailure::WriteError(_))
            | ErrorKind::Command(_)
            | ErrorKind::ServerSelection { .. }
    )
}
