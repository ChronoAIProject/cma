//! Keep and settle the deletion fences of checkpoint archives.

use std::time::Duration;

use futures_util::TryStreamExt;
use layer3_adapter::Result as AdapterResult;
use mongodb::{
    bson::{doc, DateTime, Timestamp},
    options::ReadConcern,
};
use sha2::{Digest as _, Sha256};

use super::{
    rules::{
        cleanup_answer, cleanup_tally, fence_commit, hold_row, CleanupTally, FenceCommit, HoldRow,
        HOLD_ROWS,
    },
    unavailable, CheckpointCleanup, CheckpointObjects,
};
use crate::{
    checkpoint_objects::{
        model::ManifestDoc,
        tombstones::{
            due_checkpoint_tombstone_rows, read as read_tombstone, retry_checkpoint_tombstone,
            settle_checkpoint_tombstone, CheckpointTombstoneIdentity, Tombstone,
        },
    },
    checkpoint_tombstone::{
        checkpoint_tombstone_finalization_confirmed, checkpoint_tombstone_may_finalize,
        checkpoint_tombstone_reconciled,
    },
    conversation_pending_approvals::snapshot_session,
    transaction_terminal::publication::{commit_transaction, start_transaction},
    CoreStore,
};

const READ_LIMIT: Duration = Duration::from_secs(10);

impl<O: CheckpointObjects> CheckpointCleanup<'_, O> {
    /// Replace the row of one archive by its deletion fence, in one transaction.
    // formal: core — Keep the fence after a confirmed commit and read it again after an unknown one. | MongoDB driver | Without the archive row nothing is committed. Every other end of the commit is unavailable. | checkpoint_objects::cleanup::rules::fence_commit
    pub(super) async fn retain_fence(
        &self,
        manifest: &ManifestDoc,
        now: DateTime,
    ) -> AdapterResult<bool> {
        const REFUSED: &str = "checkpoint cleanup tombstone admission failed";
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| unavailable(REFUSED))?;
        start_transaction(&mut session)
            .await
            .map_err(|_| unavailable(REFUSED))?;
        let identity = CheckpointTombstoneIdentity {
            id: &manifest.id,
            object_key: &manifest.object_key,
            sandbox_id: &manifest.sandbox_id,
        };
        let staged = CoreStore::new(self.rows.database.clone())
            .stage_checkpoint_tombstone(
                self.rows.manifests,
                self.rows.tombstones,
                identity,
                now,
                &mut session,
            )
            .await?;
        if !staged {
            return Ok(false);
        }
        match fence_commit(&commit_transaction(&mut session).await) {
            FenceCommit::Kept => Ok(true),
            FenceCommit::Uncertain => {
                let at = session.operation_time().ok_or_else(|| {
                    unavailable("checkpoint cleanup tombstone commit has no reconciliation time")
                })?;
                self.fence_stands(manifest, at).await
            }
            FenceCommit::Refused => Err(unavailable(REFUSED)),
        }
    }

    /// Read a fence whose commit had an unknown result, at the time of that commit.
    // formal: core — Accept the fence only with its exact object key and without the archive row. | MongoDB driver | Both rows are read in one snapshot; without that proof the fence is unavailable. | checkpoint_tombstone::checkpoint_tombstone_reconciled
    async fn fence_stands(&self, manifest: &ManifestDoc, at: Timestamp) -> AdapterResult<bool> {
        const REFUSED: &str = "checkpoint cleanup tombstone reconciliation failed";
        let mut snapshot = snapshot_session(self.client, Some(at))
            .await
            .map_err(|_| unavailable(REFUSED))?;
        let retained = self
            .rows
            .tombstones
            .find_one(doc! { "_id": &manifest.id })
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_LIMIT)
            .session(&mut snapshot)
            .await
            .map_err(|_| unavailable(REFUSED))?
            .map(read_tombstone)
            .transpose()?;
        let absent = self
            .rows
            .manifests
            .find_one(doc! { "_id": &manifest.id })
            .read_concern(ReadConcern::snapshot())
            .max_time(READ_LIMIT)
            .session(&mut snapshot)
            .await
            .map_err(|_| unavailable(REFUSED))?
            .is_none();
        if checkpoint_tombstone_reconciled(
            absent,
            retained.as_ref().map(Tombstone::object_key),
            &manifest.object_key,
        ) {
            Ok(true)
        } else {
            Err(unavailable(
                "checkpoint cleanup tombstone admission is uncertain",
            ))
        }
    }

    /// Delete the objects of due fences that no unfinished retirement archive holds.
    // formal: core — Read the hold before each deletion, settle a final one and plan another try for every other. | MongoDB and object storage | A hold that cannot be read ends the page. Also decided by checkpoint_tombstone_finalization_confirmed and cleanup_tally. | checkpoint_tombstone::checkpoint_tombstone_may_finalize
    pub async fn clean_fences(&self, now: DateTime) -> AdapterResult<usize> {
        let mut tally = CleanupTally::new();
        for document in due_checkpoint_tombstone_rows(self.rows.tombstones, now).await? {
            let fence = read_tombstone(document)?;
            let held = self.archive_holds(fence.object_key()).await;
            if !checkpoint_tombstone_may_finalize(held)? {
                continue;
            }
            let deleted = self.objects.finalize_delete(fence.object_key()).await;
            let step = if checkpoint_tombstone_finalization_confirmed(&deleted) {
                // Retain immutable identity for Channel history, and retire the indexed retry.
                Ok(settle_checkpoint_tombstone(self.rows.tombstones, &fence, now).await?)
            } else {
                // Back off both successful absence checks and failures. Ownership never expires.
                retry_checkpoint_tombstone(self.rows.tombstones, &fence, now).await?;
                deleted.map(|_| 1)
            };
            tally = cleanup_tally(tally, step);
        }
        cleanup_answer(tally)
    }

    /// Whether an unfinished retirement archive still needs the object under this key.
    ///
    /// Old fences retain only the content key. Resolve its existing hashed parent
    /// prefix; no new ownership inference or schema rewrite is needed.
    // formal: core — Look for the unfinished archive whose Sandbox the key names, and refuse an answer after too many rows. | MongoDB and the application's Sandbox reader | Read one row more than the rule allows; an unreadable row is no answer. | checkpoint_objects::cleanup::rules::hold_row
    pub async fn archive_holds(&self, key: &str) -> AdapterResult<bool> {
        const REFUSED: &str = "retirement archive authority is unavailable";
        let mut cursor = self
            .rows
            .sandboxes
            .find(doc! { "record.lifecycle.retirement_archive": { "$exists": true } })
            .max_time(READ_LIMIT)
            .limit(HOLD_ROWS as i64 + 1)
            .await
            .map_err(|_| unavailable(REFUSED))?;
        let mut before = 0;
        while let Some(document) = cursor.try_next().await.map_err(|_| unavailable(REFUSED))? {
            let sandbox = (self.rows.read_sandbox)(&document).map_err(|_| unavailable(REFUSED))?;
            let pending = sandbox.retirement_archive_pending();
            let named = key_names_sandbox(key, sandbox.id.as_str());
            match hold_row(before, pending, named) {
                HoldRow::Held => return Ok(true),
                HoldRow::Next => before += 1,
                HoldRow::TooMany => return Err(unavailable(REFUSED)),
            }
        }
        Ok(false)
    }
}

/// Whether an object key belongs to this Sandbox.
// formal: blocked — Compare the owner part of the key with the digest of the Sandbox. | SHA-256 digest and formatting | The verifier does not see the digest; the test passes the exact, another and a longer owner. | checkpoint_archive_cleanup::a_key_names_only_its_own_sandbox
pub fn key_names_sandbox(key: &str, sandbox_id: &str) -> bool {
    let owner = format!("{:x}", Sha256::digest(sandbox_id.as_bytes()));
    key.starts_with(&format!("cma/checkpoints/{owner}/"))
}
