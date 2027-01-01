//! Retire the checkpoint archives of a Sandbox and decide which of them may be deleted.
//!
//! `cleanup` deletes the external object between the claim and the end, and owns the transaction
//! that keeps a deletion fence.

use futures_util::TryStreamExt;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use layer3_adapter::{AdapterError, Result as AdapterResult};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::{Collection, Database};

use super::model::{read_manifest, validate_sandbox_id, ManifestDoc};
use super::purge_rules::{
    checkpoint_archive_held, checkpoint_archive_page, checkpoint_cleanup_end,
    checkpoint_cleanup_start, checkpoint_fence_settles, checkpoint_purge_complete,
    checkpoint_purge_owner_matches, checkpoint_retirement_allowed, checkpoint_sandbox_retirement,
    due_checkpoint_cleanup, CheckpointCleanupEnd, RetiredSandbox,
};
use super::retention_rules::checkpoint_archive_retired;
use crate::channel_storage_retention::{required, root_allocation_filter};
use crate::checkpoint_tombstone::checkpoint_tombstone_manifest_removed;
use crate::core_store::SANDBOXES;
use crate::DOCUMENT_SCHEMA_VERSION;

/// The stored rows that a purge reads and changes.
pub struct CheckpointArchiveRows<'a> {
    pub database: Database,
    pub manifests: &'a Collection<Document>,
    pub gates: &'a Collection<Document>,
    pub tombstones: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

impl CheckpointArchiveRows<'_> {
    /// Retire the archives of one Sandbox and read the first page of them.
    // formal: core — Refuse a purge while an unfinished retirement archive or a Channel holds the Sandbox, then retire and read its archives. | MongoDB and the application's Sandbox reader | A held Sandbox skips the Channel read. | checkpoint_objects::purge_rules::checkpoint_archive_held
    pub async fn begin_purge(&self, sandbox_id: &str) -> AdapterResult<Vec<Document>> {
        let sandbox = self
            .sandbox(
                sandbox_id,
                "Channel checkpoint retention authority is unavailable",
            )
            .await?;
        let pending = self.archive_pending(sandbox.as_ref())?;
        if checkpoint_archive_held(pending)
            || self.channel_retains(sandbox_id, sandbox.as_ref()).await?
        {
            return Err(rejected(
                "Channel checkpoint retention forbids generic sandbox purge",
            ));
        }
        self.retire_archives(sandbox_id, DateTime::now()).await?;
        self.page(doc! { "sandbox_id": sandbox_id }).await
    }

    /// Report an unfinished purge, so that its caller tries again.
    // formal: core — Read whether an archive record of the Sandbox is left. | MongoDB find_one | Pass the presence of a row. | checkpoint_objects::purge_rules::checkpoint_purge_complete
    pub async fn finish_purge(&self, sandbox_id: &str) -> AdapterResult<()> {
        let left = self
            .manifests
            .find_one(doc! { "sandbox_id": sandbox_id })
            .await
            .map_err(|_| unavailable("checkpoint purge reconciliation failed"))?
            .is_some();
        if checkpoint_purge_complete(left) {
            Ok(())
        } else {
            Err(unavailable("checkpoint archive purge has pending work"))
        }
    }

    /// Retire the archives of one page of retired Sandboxes and count these Sandboxes.
    // formal: core — Read each candidate again and retire its archives only when no Channel and no open work needs them. | MongoDB, Layer 2 Sandbox and the application's Sandbox reader | Retirement cannot be undone, so an orphaned archive or a missing runtime alone never causes it. | checkpoint_objects::purge_rules::checkpoint_retirement_allowed
    pub async fn retire_deleted_sandboxes(&self, now: DateTime) -> AdapterResult<usize> {
        let candidates: Vec<Document> = self
            .manifests
            .aggregate(retired_candidates())
            .await
            .map_err(|_| unavailable("deleted sandbox archive scan failed"))?
            .try_collect()
            .await
            .map_err(|_| unavailable("deleted sandbox archive scan failed"))?;
        let mut retired = 0;
        for candidate in candidates {
            let id = candidate
                .get_str("_id")
                .map_err(|_| unavailable("deleted sandbox archive identity is corrupt"))?;
            let Some(document) = self
                .sandbox(id, "deleted sandbox archive authority is unavailable")
                .await?
            else {
                continue;
            };
            if self.channel_retains(id, Some(&document)).await? {
                continue;
            }
            let sandbox = (self.read_sandbox)(&document)
                .map_err(|_| unavailable("deleted sandbox archive authority is corrupt"))?;
            if !checkpoint_retirement_allowed(retired_sandbox(&sandbox), id) {
                continue;
            }
            self.retire_archives(id, now).await?;
            retired += 1;
        }
        Ok(retired)
    }

    /// Read the first page of archives whose cleanup time has come.
    // formal: core — Read uploading and deleting archives through the given time. | BSON document | Render the states and the comparison of the rule. | checkpoint_objects::purge_rules::due_checkpoint_cleanup
    pub async fn due_cleanups(&self, now: DateTime) -> AdapterResult<Vec<Document>> {
        let due = due_checkpoint_cleanup(now);
        let [uploading, deleting] = due.states;
        self.page(doc! {
            "state": { "$in": [uploading, deleting] },
            "cleanup_after": { (due.comparison): due.through },
        })
        .await
    }

    /// Freeze one archive before its object is deleted. A late publisher must lose.
    // formal: core — Read the holder again and change only the state that the rule names. | MongoDB update_one and the application's Sandbox reader | A lost claim deletes nothing. | checkpoint_objects::purge_rules::checkpoint_cleanup_start
    pub async fn claim_cleanup(&self, manifest: &ManifestDoc) -> AdapterResult<bool> {
        // A full-data archive hold protects even incomplete source uploads. Channel
        // retention protects published history, but still cleans abandoned stages.
        let sandbox = self
            .sandbox(
                &manifest.sandbox_id,
                "retirement archive authority is unavailable",
            )
            .await?;
        let pending = self.archive_pending(sandbox.as_ref())?;
        let Some(claim) = checkpoint_cleanup_start(pending, manifest.state as u8, &manifest.id)
        else {
            return Ok(false);
        };
        let changed = self
            .manifests
            .update_one(
                cleanup_manifest_filter(
                    claim.id,
                    &manifest.sandbox_id,
                    &manifest.object_key,
                    &claim.from,
                ),
                doc! { "$set": { "state": claim.to } },
            )
            .await
            .map_err(|_| unavailable("checkpoint archive cleanup claim failed"))?;
        Ok(checkpoint_archive_retired(changed.matched_count))
    }

    /// Settle a kept fence when its object is already deleted for good, and report whether it is kept.
    // formal: core — Settle only a retained fence of a final deletion. | MongoDB update_one | Match the exact archive and object key while a retry is planned. | checkpoint_objects::purge_rules::checkpoint_fence_settles
    pub async fn settle_fence(
        &self,
        manifest: &ManifestDoc,
        retained: bool,
        permanently_deleted: bool,
        now: DateTime,
    ) -> AdapterResult<bool> {
        if checkpoint_fence_settles(retained, permanently_deleted) {
            self.tombstones
                .update_one(
                    doc! {
                        "_id": &manifest.id,
                        "$expr": { "$eq": ["$object_key", { "$literal": &manifest.object_key }] },
                        "next_attempt_at": { "$exists": true },
                    },
                    doc! { "$set": { "deletion_fenced_at": now }, "$unset": { "next_attempt_at": "" } },
                )
                .await
                .map_err(|_| unavailable("checkpoint deletion fence settlement failed"))?;
        }
        Ok(retained)
    }

    /// Remove the record of a deleted archive and report whether it was the claimed one.
    // formal: core — Require one removed record. | MongoDB delete_one | Match the exact archive, its deleting state and its object key. | checkpoint_tombstone::checkpoint_tombstone_manifest_removed
    pub async fn remove_manifest(&self, manifest: &ManifestDoc) -> AdapterResult<bool> {
        let removed = self
            .manifests
            .delete_one(cleanup_manifest_filter(
                &manifest.id,
                &manifest.sandbox_id,
                &manifest.object_key,
                &["deleting"],
            ))
            .await
            .map_err(|_| unavailable("checkpoint archive cleanup confirmation failed"))?;
        Ok(checkpoint_tombstone_manifest_removed(removed.deleted_count))
    }

    // formal: core — Close the gate of the Sandbox first, then change the states that the rule names. | MongoDB | Each write names the same Sandbox; a published archive becomes due at the given time. | checkpoint_objects::purge_rules::checkpoint_sandbox_retirement
    async fn retire_archives(&self, sandbox_id: &str, now: DateTime) -> AdapterResult<()> {
        validate_sandbox_id(sandbox_id)?;
        let change = checkpoint_sandbox_retirement();
        self.gates
            .update_one(
                doc! {
                    "_id": sandbox_id,
                    "document_schema_version": {
                        "$eq": DOCUMENT_SCHEMA_VERSION,
                        "$not": { "$type": "array" },
                    },
                },
                doc! { "$set": { "retired": true }, "$inc": { "serial": 1_i64 } },
            )
            .upsert(true)
            .await
            .map_err(|_| unavailable("checkpoint sandbox retirement gate failed"))?;
        self.manifests
            .delete_many(retirement_filter(sandbox_id, change.receipt))
            .await
            .map_err(|_| unavailable("checkpoint archive receipt retirement failed"))?;
        self.manifests
            .update_many(
                retirement_filter(sandbox_id, change.published),
                doc! { "$set": { "state": change.to, "cleanup_after": now } },
            )
            .await
            .map_err(|_| unavailable("checkpoint sandbox archive retirement failed"))?;
        self.manifests
            .update_many(
                retirement_filter(sandbox_id, change.uploading),
                doc! { "$set": { "state": change.to } },
            )
            .await
            .map_err(|_| unavailable("checkpoint sandbox upload retirement failed"))?;
        Ok(())
    }

    // formal: core — Read one page of the given archives. | MongoDB find | Render the order and the size of the rule. | checkpoint_objects::purge_rules::checkpoint_archive_page
    async fn page(&self, filter: Document) -> AdapterResult<Vec<Document>> {
        let page = checkpoint_archive_page();
        let [first, second] = page.order;
        self.manifests
            .find(filter)
            .sort(doc! { (first.0): first.1, (second.0): second.1 })
            .limit(page.limit)
            .await
            .map_err(|_| unavailable("checkpoint archive cleanup scan failed"))?
            .try_collect()
            .await
            .map_err(|_| unavailable("checkpoint archive cleanup scan failed"))
    }

    // formal: no decision — Read the Sandbox row with this ID and the caller's diagnostic.
    async fn sandbox(&self, id: &str, failure: &'static str) -> AdapterResult<Option<Document>> {
        self.sandboxes
            .find_one(doc! { "_id": id })
            .await
            .map_err(|_| unavailable(failure))
    }

    // formal: no decision — Read the archive state of the observed Sandbox.
    fn archive_pending(&self, row: Option<&Document>) -> AdapterResult<Option<bool>> {
        row.map(|row| {
            (self.read_sandbox)(row)
                .map(|sandbox| sandbox.retirement_archive_pending())
                .map_err(|_| unavailable("retirement archive authority is corrupt"))
        })
        .transpose()
    }

    // formal: no decision — Ask the Channel retention reader about the observed row.
    async fn channel_retains(&self, id: &str, row: Option<&Document>) -> AdapterResult<bool> {
        required(&self.database, id, row, None)
            .await
            .map_err(|_| unavailable("Channel checkpoint retention authority is unavailable"))
    }
}

// formal: no decision — Render the original Sandbox and supplied state as whole values alongside the indexed Sandbox selector.
fn retirement_filter(sandbox_id: &str, state: &str) -> Document {
    doc! {
        "sandbox_id": sandbox_id,
        "$expr": { "$and": [
            { "$eq": ["$sandbox_id", { "$literal": sandbox_id }] },
            { "$eq": ["$state", { "$literal": state }] },
        ] },
    }
}

// formal: no decision — Render the decoded archive identity and the supplied cleanup states as whole BSON values.
pub(super) fn cleanup_manifest_filter(
    id: &str,
    sandbox_id: &str,
    object_key: &str,
    states: &[&str],
) -> Document {
    doc! {
        "_id": id,
        "$expr": { "$and": [
            { "$eq": ["$sandbox_id", { "$literal": sandbox_id }] },
            { "$eq": ["$object_key", { "$literal": object_key }] },
            { "$in": ["$state", { "$literal": states.to_vec() }] },
        ] },
    }
}

/// Read one archive of a purge and refuse the archive of another Sandbox as corrupt.
// formal: core — Decode the archive and compare its Sandbox. | BSON document | Pass the stored Sandbox. | checkpoint_objects::purge_rules::checkpoint_purge_owner_matches
pub fn purged_manifest(document: Document, sandbox_id: &str) -> AdapterResult<ManifestDoc> {
    let manifest = read_manifest(document)?;
    if checkpoint_purge_owner_matches(&manifest.sandbox_id, sandbox_id) {
        Ok(manifest)
    } else {
        Err(unavailable("checkpoint purge ownership is corrupt"))
    }
}

/// How the cleanup of an archive ends after its object was deleted.
// formal: core — Name the end from the export origin, the upload and the answer of the object storage. | checkpoint_objects::purge_rules::checkpoint_cleanup_end
pub fn cleanup_end(manifest: &ManifestDoc, permanently_deleted: bool) -> CheckpointCleanupEnd {
    checkpoint_cleanup_end(
        manifest.snapshot_export.is_some(),
        manifest.upload_confirmed,
        permanently_deleted,
    )
}

// formal: blocked — Name the status, the operation and the open work of a stored Sandbox. | Layer 2 Sandbox | The verifier does not see the Sandbox; purge_rules::checkpoint_retirement_allowed judges each value, and the test changes one field at a time. | checkpoint_archive_purge::each_kind_of_open_work_keeps_the_archives
pub fn retired_sandbox(sandbox: &Sandbox) -> RetiredSandbox<'_> {
    RetiredSandbox {
        archive_pending: sandbox.retirement_archive_pending(),
        id: sandbox.id.as_str(),
        status: sandbox.status,
        runtime: sandbox.runtime.is_some(),
        provision: sandbox.lifecycle.runtime_provision.is_some(),
        operation: sandbox.operation_lease().map(|lease| lease.op_kind),
        capture: sandbox.lifecycle.checkpoint_capture.is_some(),
    }
}

/// Find retired Sandboxes that still own archives, in the order of their IDs.
// formal: blocked — Select one page of retired Sandboxes and leave out the roots that a Channel retains. | MongoDB aggregation | The verifier does not see the pipeline; the test fixes it exactly. Every candidate is read and decided again. | checkpoint_archive_purge::the_scan_leaves_out_channel_roots_before_its_page
pub fn retired_candidates() -> Vec<Document> {
    let change = checkpoint_sandbox_retirement();
    vec![
        doc! { "$match": { "state": { "$in": [change.published, change.uploading, change.receipt] } } },
        doc! { "$group": { "_id": "$sandbox_id" } },
        doc! { "$lookup": { "from": SANDBOXES, "localField": "_id", "foreignField": "_id", "as": "sandbox" } },
        doc! { "$match": { "sandbox.status": "retired" } },
        // Filter retained roots before the page limit so they cannot starve
        // ordinary retirement cleanup, even when canonical markers were lost.
        doc! { "$match": {
            "sandbox.channel_creation": { "$exists": false },
            "sandbox.channel_provisioning": { "$exists": false },
            "sandbox.channel_home_provenance": { "$exists": false },
            "sandbox.channel_home_prepare_evidence": { "$exists": false },
            "sandbox.channel_retirement": { "$exists": false },
            "sandbox.channel_storage_retention": { "$exists": false },
        } },
        doc! { "$lookup": { "from": "bridge_allocations", "localField": "_id",
        "foreignField": "sandbox_admission.sandbox_id", "pipeline": [
            { "$limit": 1 }, { "$project": { "_id": 1 } },
        ], "as": "channel_admission" } },
        doc! { "$match": { "channel_admission": { "$size": 0 } } },
        doc! { "$lookup": { "from": "bridge_allocations", "localField": "_id",
        "foreignField": "record.placement.target.sandbox_id", "pipeline": [
            { "$match": root_allocation_filter() },
            { "$limit": 1 }, { "$project": { "_id": 1 } },
        ], "as": "channel_allocation" } },
        doc! { "$match": { "channel_allocation": { "$size": 0 } } },
        doc! { "$sort": { "_id": 1 } },
        doc! { "$limit": checkpoint_archive_page().limit },
        doc! { "$project": { "_id": 1 } },
    ]
}

// formal: no decision — Wrap the original fixed diagnostic.
fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}

// formal: no decision — Wrap the original fixed refusal.
fn rejected(message: &'static str) -> AdapterError {
    AdapterError::Rejected(message.into())
}
