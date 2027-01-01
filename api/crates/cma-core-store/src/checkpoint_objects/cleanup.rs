//! Delete the external objects of checkpoint archives between their stored steps.

use std::{future::Future, time::SystemTime};

use layer3_adapter::{AdapterError, Result as AdapterResult};
use mongodb::{bson::DateTime, Client};

use super::{
    model::{read_manifest, validate_sandbox_id, ManifestDoc},
    purge::{cleanup_end, purged_manifest, CheckpointArchiveRows},
    purge_rules::CheckpointCleanupEnd,
};

mod fences;
#[doc(hidden)]
pub mod rules;
use rules::{cleanup_answer, cleanup_tally, CleanupTally};

pub use fences::key_names_sandbox;

/// The storage that holds the objects of the archives.
pub trait CheckpointObjects: Sync {
    /// True only when the storage durably refuses a later write to this key.
    fn finalize_delete(&self, key: &str) -> impl Future<Output = AdapterResult<bool>> + Send;
}

/// One store of archives with the storage of its objects.
pub struct CheckpointCleanup<'a, O> {
    pub client: &'a Client,
    pub rows: CheckpointArchiveRows<'a>,
    pub objects: &'a O,
}

impl<O: CheckpointObjects> CheckpointCleanup<'_, O> {
    /// Retire one Sandbox and delete its external objects and durable upload stages.
    ///
    /// Work is deliberately bounded. `Unavailable` after partial progress asks the
    /// lifecycle worker to retry; each retry continues idempotently.
    // formal: blocked — Retire the archives of the Sandbox, clean one page of them and ask whether any is left. | Awaited MongoDB driver and object storage | begin_purge, purged_manifest and finish_purge decide; the first failure ends the purge. | store::checkpoint_objects::mongo_integration_tests::ambiguous_historical_purge_reconciles_the_exact_tombstone
    pub async fn purge_sandbox(&self, sandbox_id: &str) -> AdapterResult<()> {
        validate_sandbox_id(sandbox_id)?;
        for document in self.rows.begin_purge(sandbox_id).await? {
            let manifest = purged_manifest(document, sandbox_id)?;
            self.cleanup_archive(&manifest, DateTime::now()).await?;
        }
        self.rows.finish_purge(sandbox_id).await
    }

    /// Retire the archives of retired Sandboxes, then clean due archives and due fences.
    // formal: core — Run all three steps, add what they have completed and report the first failure. | MongoDB and object storage | A failed step never stops the next one. Also decided by cleanup_answer. | checkpoint_objects::cleanup::rules::cleanup_tally
    pub async fn run(&self, now: SystemTime) -> AdapterResult<usize> {
        let now = DateTime::from_system_time(now);
        let retired = self.rows.retire_deleted_sandboxes(now).await;
        let tally = cleanup_tally(CleanupTally::new(), retired);
        let tally = cleanup_tally(tally, self.clean_archives(now).await);
        let tally = cleanup_tally(tally, self.clean_fences(now).await);
        cleanup_answer(tally)
    }

    // formal: core — Clean one page of due archives, count each finished one and report the first failure. | MongoDB and object storage | A corrupt row ends the page; a failed cleanup does not. Also decided by cleanup_answer. | checkpoint_objects::cleanup::rules::cleanup_tally
    async fn clean_archives(&self, now: DateTime) -> AdapterResult<usize> {
        let mut tally = CleanupTally::new();
        for document in self.rows.due_cleanups(now).await? {
            let manifest = read_manifest(document)?;
            let finished = self.cleanup_archive(&manifest, now).await;
            tally = cleanup_tally(tally, finished.map(usize::from));
        }
        cleanup_answer(tally)
    }

    // formal: blocked — Claim one archive, delete its object, then remove its row or keep its fence. | Awaited MongoDB driver and object storage | claim_cleanup decides whether the object is deleted and cleanup_end names the end. | store::checkpoint_objects::mongo_integration_tests::deletion_fence_tests::due_tombstone_checks_archive_hold_before_finalizing_object
    async fn cleanup_archive(&self, manifest: &ManifestDoc, now: DateTime) -> AdapterResult<bool> {
        if !self.rows.claim_cleanup(manifest).await? {
            return Ok(false);
        }
        let permanently_deleted = self.objects.finalize_delete(&manifest.object_key).await?;
        match cleanup_end(manifest, permanently_deleted) {
            CheckpointCleanupEnd::Remove => self.rows.remove_manifest(manifest).await,
            CheckpointCleanupEnd::Fence => {
                let retained = self.retain_fence(manifest, now).await?;
                self.rows
                    .settle_fence(manifest, retained, permanently_deleted, now)
                    .await
            }
        }
    }
}

// formal: no decision — Construct the unavailable error with the caller's message.
fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}
