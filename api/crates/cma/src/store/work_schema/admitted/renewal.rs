//! Same-epoch renewal of the live Active receiver grant.
use super::*;
use mongodb::error::{ErrorKind, WriteFailure};

impl MongoSandboxStore {
    /// Extend this member's still-live grant of exactly `epoch` on the
    /// unchanged Active snapshot. This never reserves a grant or advances the
    /// epoch, and it reports success only for an extension that was applied:
    /// - a write that matched nothing, or failed before it could apply, is a
    ///   loss;
    /// - an ambiguous write is renewed only if a majority read proves the
    ///   expiry advanced past both the captured incumbent and the request.
    pub(crate) async fn renew_active_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let Some(filter) = live_receiver_filter(scope, sandbox, epoch, purpose)? else {
            return Ok(None);
        };
        let Some(incumbent) = self
            .read_active_credential_receiver(scope, sandbox, epoch, purpose)
            .await?
        else {
            return Ok(None);
        };
        let requested = incumbent
            .server_now_ms
            .checked_add(ACTIVE_RECEIVER_GRANT_MS)
            .ok_or(SandboxStoreError::Conflict)?;
        let write = self
            .sandboxes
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
            Err(_) => Ok(self
                .read_active_credential_receiver(scope, sandbox, epoch, purpose)
                .await?
                .filter(|current| {
                    current.owner_epoch == epoch
                        && current.write_fence == incumbent.write_fence
                        && current.expires_at_ms > incumbent.expires_at_ms
                        && current.expires_at_ms >= requested
                })),
        }
    }
}

/// The exact live grant of `epoch` held by this member on the unchanged
/// Active snapshot: its runtime, credential, fence and (for delivery) revision.
pub(super) fn live_receiver_filter(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    epoch: u64,
    purpose: ActiveReceiverPurpose,
) -> Result<Option<Document>, SandboxStoreError> {
    let Some((mut filter, generation, fence)) = active_receiver_snapshot(scope, sandbox, purpose)?
    else {
        return Ok(None);
    };
    if epoch == 0 {
        return Ok(None);
    }
    let epoch = signed(epoch, "Active receiver epoch").map_err(SandboxStoreError::Corrupt)?;
    filter.insert("runtime_generation", generation);
    filter.insert("owner_epoch", epoch);
    filter.insert("active_credential_receiver.epoch", epoch);
    filter.insert(
        "active_credential_receiver.member",
        scope.member_instance_id,
    );
    filter.insert("active_credential_receiver.write_fence", fence);
    let revision_match = match purpose {
        ActiveReceiverPurpose::CredentialDelivery => {
            doc! { "$eq": ["$active_credential_receiver.revision", "$revision"] }
        }
        ActiveReceiverPurpose::Workspace => doc! { "$literal": true },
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
