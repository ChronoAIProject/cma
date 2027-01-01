//! The transaction that releases the verified archive of a retiring Sandbox.

use std::future::Future;

use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{retirement_archive::RetirementArchiveReceipt, Sandbox};
use layer3_adapter::permanent_custody::{digest, ObjectReceipt};
use mongodb::{
    bson::{deserialize_from_bson, doc, serialize_to_vec, Bson, Document},
    options::ReadConcern,
    Client, ClientSession, Collection,
};

use super::{
    evidence::{
        check_receipt, read_verification, verify_receipt, ADMITTED, MANIFEST, ORIGINAL, RESTORE,
        RESTORE_EVIDENCE,
    },
    original::{
        accepted, binary, leased_fence, release_filter, retirement_fence, verify_original_seal,
        OriginalReaders,
    },
    release_rules::{
        archive_commit_seen, archive_evidence_next, archive_release_next, archive_source_open,
        archive_successor, ArchiveEvidenceNext, ArchiveReleaseNext,
    },
    ExclusionReceipt, Request, Result, REFUSED,
};
use crate::{
    agent_output_telemetry::inherit_commands,
    conversation_pending_approvals::snapshot_session,
    reconciliation_wait::wait_for_reconciliation,
    rules::{commit_plan, confirms_archive_commit, finish_archive, CommitPlan, CommitReceipt},
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal as _,
    },
    worktrees::rules::cas_matched_one,
};

/// Marks a row whose usage is being captured.
const CAPTURE_FENCE: &str = "usage_capture_fence_v1";

/// What the release of an archive takes from the application.
pub trait ArchiveReleasePort: Sync {
    const READERS: OriginalReaders;

    /// Read the private release authority of a request again and prove it for the present time.
    fn authority(&self, request: &Request) -> Result<ExclusionReceipt>;
    /// Whether the row still holds this fence in this transaction.
    fn fence_current(
        &self,
        sandbox_id: &str,
        fence: u64,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool>> + Send;
    /// Update the retiring row under its fence, and answer whether it was still that row.
    fn update_retiring(
        &self,
        sandbox_id: &str,
        fence: u64,
        update: Document,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool>> + Send;
    /// Meter the Sandbox after its update, from the sequence and revision that were read.
    fn record_usage(
        &self,
        sandbox: &Sandbox,
        sequence: u64,
        revision: u64,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<()>> + Send;
}

/// The archives of retiring Sandboxes.
pub struct ArchiveRelease<'a, P> {
    pub client: &'a Client,
    pub parents: Collection<Document>,
    pub port: &'a P,
}

impl<P: ArchiveReleasePort> ArchiveRelease<'_, P> {
    /// Read the row of a Sandbox.
    // formal: blocked — Read one row by its identity. | Awaited MongoDB driver | No choice here: a missing row is refused. | store::retirement_archive::tests::durable_hold_refuses_stale_workers_saves_and_unverified_completion
    pub async fn inspect(&self, sandbox_id: &str) -> Result<Document> {
        self.parents
            .find_one(doc! {"_id": sandbox_id})
            .await
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)
    }

    /// The exact source of an archive.
    // formal: no decision — Read the row and ask for its source there.
    pub async fn original(&self, request: &Request, bytes: &[u8]) -> Result<Vec<u8>> {
        let row = self.inspect(&request.sandbox_id).await;
        row.and_then(|row| archive_source(&row, request, bytes, P::READERS))
    }

    /// The receipt of one kept object of an archive.
    // formal: no decision — Read the row and ask for its receipt there.
    pub async fn reference(
        &self,
        request: &Request,
        bytes: &[u8],
        field: &str,
    ) -> Result<ObjectReceipt> {
        let row = self.inspect(&request.sandbox_id).await;
        row.and_then(|row| archive_reference(&row, request, bytes, field, P::READERS))
    }

    /// Retain the exact verification bytes that the custody reader authenticated.
    /// The completion transaction checks this binding again before release.
    // formal: core — Write the evidence at most once, and accept only the same bytes after a lost or refused write. | MongoDB driver | The archive is proved before each comparison. | retirement_archive::release_rules::archive_evidence_next
    pub async fn retain_verification(
        &self,
        request: &Request,
        bytes: &[u8],
        verification: &[u8],
    ) -> Result<()> {
        let mut tried = false;
        loop {
            let row = self.inspect(&request.sandbox_id).await?;
            let (parent, kept) = evidence_kept(&row, request, bytes, verification, P::READERS)?;
            match archive_evidence_next(kept, tried) {
                ArchiveEvidenceNext::Kept => return Ok(()),
                ArchiveEvidenceNext::Refuse => return Err(REFUSED),
                ArchiveEvidenceNext::Write => tried = true,
            }
            let evidence = doc! {"$set": {RESTORE_EVIDENCE: binary(verification)}};
            let written = self
                .parents
                .update_one(evidence_filter(&row, &parent)?, evidence)
                .await;
            if written.is_ok_and(|written| cas_matched_one(written.matched_count)) {
                return Ok(());
            }
        }
    }

    /// Release an archive, or confirm an identical release.
    // formal: blocked — Open a session, stage the release and send one commit. | Awaited MongoDB driver | A refusal before the commit aborts the session and stays the answer. | store::retirement_archive::tests::completion_tests::changed_or_unreadable_final_authority_preserves_hold_and_committed_replay
    pub async fn complete(
        &self,
        request: &Request,
        bytes: &[u8],
        receipt: &RetirementArchiveReceipt,
    ) -> Result<()> {
        receipt.validate().map_err(|_| REFUSED)?;
        let mut session = self.client.start_session().await.map_err(|_| REFUSED)?;
        start_transaction(&mut session).await.map_err(|_| REFUSED)?;
        let staged = self.stage(&mut session, request, bytes, receipt).await;
        if staged.is_err() {
            let _ = session.abort_guarded().await;
            return staged;
        }
        self.commit(session, request, bytes, Some(receipt)).await
    }

    // formal: core — Refuse another receipt, replay the same one, and release only a proved archive under its fence. | MongoDB driver and the private authority | A leased row must still hold its fence, even for a replay. | retirement_archive::release_rules::archive_release_next
    async fn stage(
        &self,
        session: &mut ClientSession,
        request: &Request,
        bytes: &[u8],
        receipt: &RetirementArchiveReceipt,
    ) -> Result<()> {
        let row = self
            .parents
            .find_one(doc! {"_id": &request.sandbox_id})
            .session(&mut *session)
            .await
            .map_err(|_| REFUSED)?
            .ok_or(REFUSED)?;
        // A sealed parent may advance to Retired and still replay the exact
        // historical receipt. Check its current fence before consulting it.
        if let Some(fence) = leased_fence(&row)? {
            let sandbox = &request.sandbox_id;
            if !self.port.fence_current(sandbox, fence, session).await? {
                return Err(REFUSED);
            }
        }
        let mut parent = accepted(&row, request, bytes, P::READERS)?;
        let gate = parent
            .lifecycle
            .retirement_archive
            .as_mut()
            .ok_or(REFUSED)?;
        let same = gate.verified.as_ref().map(|kept| kept == receipt);
        match archive_release_next(same, row.contains_key(RESTORE_EVIDENCE)) {
            ArchiveReleaseNext::Refuse => return Err(REFUSED),
            ArchiveReleaseNext::Replay => return Ok(()),
            ArchiveReleaseNext::ProveReplay => return proved(&row, request, receipt, P::READERS),
            ArchiveReleaseNext::Release => proved(&row, request, receipt, P::READERS)?,
        }
        let fence = retirement_fence(&row)?;
        gate.verified = Some(receipt.clone());
        // Validate the exact original private authority after all census I/O.
        // Committed identical receipts above reconcile without reopening admission.
        let authority = self.port.authority(request)?;
        self.advance(session, &row, parent, None).await?;
        self.guard_release(session, request, &authority, fence)
            .await?;
        // A delayed final write acknowledgement can outlive its proof.
        // Abort before sending commit if admission is no longer current.
        self.port.authority(request).map(drop)
    }

    /// Write the next revision of an archived Sandbox, with its kept original on admission.
    // formal: core — Write only the next revision of a row without a usage capture, under the fence of its retirement. | MongoDB driver | The application meters the same step in the same transaction. Also decided by retirement_archive::original_rules::archive_fence_held. | retirement_archive::release_rules::archive_successor
    pub async fn advance(
        &self,
        session: &mut ClientSession,
        row: &Document,
        mut next: Sandbox,
        original: Option<Document>,
    ) -> Result<()> {
        let fence = retirement_fence(row)?;
        let revision = next.revision;
        next.revision =
            archive_successor(row.contains_key(CAPTURE_FENCE), revision).ok_or(REFUSED)?;
        next.updated_at = layer2_core::now_rfc3339();
        next.validate().map_err(|_| REFUSED)?;
        let mut fields = doc! {
            "record": record_bson(&next).map_err(|_| REFUSED)?,
            "revision": signed(next.revision, "archive revision").map_err(|_| REFUSED)?,
            "updated_at": &next.updated_at,
        };
        if let Some(original) = original {
            let admitted = serialize_to_vec(&next).map_err(|_| REFUSED)?;
            fields.insert(ADMITTED, digest(&admitted));
            fields.insert(ORIGINAL, original);
        }
        let sequence = row.get_i64("last_seq").map_err(|_| REFUSED)?;
        let sequence = u64::try_from(sequence).map_err(|_| REFUSED)?;
        // The caller read the original archive and revision in this same
        // transaction. A concurrent replacement also conflicts on this row.
        let update = doc! {"$set": fields, "$inc": {"runtime_writer_claim_fence": 1_i64}};
        let sandbox = next.id.as_str();
        if !self
            .port
            .update_retiring(sandbox, fence, update, session)
            .await?
        {
            return Err(REFUSED);
        }
        self.port
            .record_usage(&next, sequence, revision, session)
            .await
    }

    /// Last transactional write: server time, not the CLI clock, admits the
    /// release. A delayed command or expired lease aborts the whole transition,
    /// including its usage event. No source or custody I/O follows this write.
    // formal: core — Release only the row that still holds its fence while the authority is valid. | MongoDB driver and the private authority | The filter compares the authority with the database clock. Also decided by retirement_archive::original_rules::archive_release_window. | worktrees::rules::cas_matched_one
    async fn guard_release(
        &self,
        session: &mut ClientSession,
        request: &Request,
        authority: &ExclusionReceipt,
        fence: u64,
    ) -> Result<()> {
        // Read again immediately before the guard too: the original proof must remain
        // readable and byte-identical even if the usage write took a long time.
        self.port.authority(request)?;
        let mut filter = release_filter(request, authority)?;
        filter.insert("status", "retiring");
        let fence = signed(fence, "archive fence").map_err(|_| REFUSED)?;
        filter.insert("op_lease.op_fence", fence);
        let guarded = self
            .parents
            .update_one(filter, doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}})
            .session(session)
            .await
            .map_err(|_| REFUSED)?;
        if cas_matched_one(guarded.matched_count) {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }

    /// Commit the admission or the release of an archive.
    // formal: core — Accept a confirmed commit, and read an unanswered one at its own time. | MongoDB driver and Tokio | Every other end is refused and nothing is written again. Also decided by rules::commit_plan. | retirement_archive::release_rules::archive_commit_seen
    pub async fn commit(
        &self,
        mut session: ClientSession,
        request: &Request,
        bytes: &[u8],
        verified: Option<&RetirementArchiveReceipt>,
    ) -> Result<()> {
        let end = commit_transaction(&mut session).await;
        match commit_plan(archive_commit_seen(&end, session.operation_time())) {
            CommitPlan::Committed => Ok(()),
            CommitPlan::ReadSnapshotAt(at) => {
                let readers = P::READERS;
                let (client, parents) = (self.client.clone(), self.parents.clone());
                let (request, bytes) = (request.clone(), bytes.to_vec());
                let verified = verified.cloned();
                // An unpinned majority read can precede a committed write
                // whose acknowledgement was lost. Use its commit-time
                // snapshot, with the shared bounded reconciliation budget.
                wait_for_reconciliation(
                    "retirement archive commit",
                    inherit_commands(async move {
                        let mut session = snapshot_session(&client, Some(at))
                            .await
                            .map_err(|_| REFUSED)?;
                        let row = parents
                            .find_one(doc! {"_id": &request.sandbox_id})
                            .read_concern(ReadConcern::snapshot())
                            .session(&mut session)
                            .await
                            .map_err(|_| REFUSED)?
                            .ok_or(REFUSED)?;
                        commit_stands(&row, &request, &bytes, verified.as_ref(), readers)
                    }),
                )
                .await
                .map_err(|_| REFUSED)?
            }
            CommitPlan::NotCommitted | CommitPlan::Unknown => Err(REFUSED),
        }
    }
}

/// The exact source of an archive, or of a row that this request may still archive.
// formal: core — Give the row itself only while it is the exact source of the request. | BSON and the application's Sandbox reader | An admitted archive gives its kept source after retirement_archive::original_rules::archive_original_bound. | retirement_archive::release_rules::archive_source_open
pub fn archive_source(
    row: &Document,
    request: &Request,
    bytes: &[u8],
    readers: OriginalReaders,
) -> Result<Vec<u8>> {
    let Some(original) = row.get(ORIGINAL) else {
        let source = serialize_to_vec(row).map_err(|_| REFUSED)?;
        let parent = (readers.sandbox)(row).map_err(|_| REFUSED)?;
        let open = archive_source_open(
            (&digest(&source), &request.source_sha256),
            (parent.revision, request.expected_revision),
            parent.status,
            parent.lifecycle.retirement_archive.is_some(),
        );
        return if open { Ok(source) } else { Err(REFUSED) };
    };
    accepted(row, request, bytes, readers)?;
    let source = original
        .as_document()
        .and_then(|original| original.get("source"));
    match source {
        Some(Bson::Binary(source)) => Ok(source.bytes.clone()),
        _ => Err(REFUSED),
    }
}

/// The receipt of one kept object of an archive.
// formal: blocked — Decode a receipt only after the archive is bound to its request. | BSON and Serde | No choice here: a missing or malformed receipt is refused. | retirement_archive_release::an_object_is_named_only_for_its_own_request
pub fn archive_reference(
    row: &Document,
    request: &Request,
    bytes: &[u8],
    field: &str,
    readers: OriginalReaders,
) -> Result<ObjectReceipt> {
    accepted(row, request, bytes, readers)?;
    let stored = row.get(field).ok_or(REFUSED)?;
    deserialize_from_bson(stored.clone()).map_err(|_| REFUSED)
}

/// Prove an archive with these verification bytes, and compare them with the kept ones.
///
/// The answer is none while no evidence is kept.
// formal: blocked — Bind the archive, its seal, the verification and a stored receipt one after the other. | BSON and Serde | Each step has its own rule in original_rules and evidence; the first refusal stays. rules::archive_receipt_matches compares a stored receipt. | retirement_archive_release::evidence_is_kept_once_with_the_same_bytes
pub fn evidence_kept(
    row: &Document,
    request: &Request,
    bytes: &[u8],
    verification: &[u8],
    readers: OriginalReaders,
) -> Result<(Sandbox, Option<bool>)> {
    let parent = accepted(row, request, bytes, readers)?;
    verify_original_seal(row, request, readers)?;
    let checked = read_verification(row, request, verification)?;
    let gate = parent
        .lifecycle
        .retirement_archive
        .as_ref()
        .ok_or(REFUSED)?;
    if let Some(receipt) = &gate.verified {
        check_receipt(&checked, verification, receipt)?;
    }
    let kept = row
        .get(RESTORE_EVIDENCE)
        .map(|kept| *kept == binary(verification));
    Ok((parent, kept))
}

/// Match exactly the archive that was read, without evidence.
// formal: blocked — Bind the gate, the lease and every kept object of the row that was read. | BSON | MongoDB compares whole values, including the released owner slot on a leased row. | retirement_archive_release::evidence_binds_the_exact_archive_that_was_read
pub fn evidence_filter(row: &Document, parent: &Sandbox) -> Result<Document> {
    let leased = leased_fence(row)?.is_some();
    let gate = row
        .get_document("record")
        .and_then(|record| record.get_document("lifecycle"))
        .and_then(|lifecycle| lifecycle.get_document("retirement_archive"))
        .map_err(|_| REFUSED)?;
    let kept = |field| row.get(field).cloned().ok_or(REFUSED);
    let status = row.get_str("status").map_err(|_| REFUSED)?;
    let revision = signed(parent.revision, "archive revision").map_err(|_| REFUSED)?;
    let lease = if leased {
        doc! { "$and": [
            { "$eq": ["$op_lease", { "$literal": kept("op_lease")? }] },
            { "$eq": ["$owner_slot_released", { "$literal": true }] },
        ] }
    } else {
        doc! { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] }
    };
    Ok(doc! {
        "_id": parent.id.as_str(),
        "$expr": { "$and": [
            lease,
            { "$eq": ["$status", { "$literal": status }] },
            { "$eq": ["$owner", { "$literal": parent.owner.as_str() }] },
            { "$eq": ["$revision", { "$literal": revision }] },
            { "$eq": ["$record.lifecycle.retirement_archive", { "$literal": gate }] },
            { "$eq": [format!("${ORIGINAL}"), { "$literal": kept(ORIGINAL)? }] },
            { "$eq": [format!("${MANIFEST}"), { "$literal": kept(MANIFEST)? }] },
            { "$eq": [format!("${RESTORE}"), { "$literal": kept(RESTORE)? }] },
        ] },
        RESTORE_EVIDENCE: { "$exists": false },
    })
}

// formal: core — Compare the receipt only with an archive whose original is sealed. | BSON, Serde and SHA-256 | Also decided by rules::archive_receipt_matches. | rules::finish_archive
fn proved(
    row: &Document,
    request: &Request,
    receipt: &RetirementArchiveReceipt,
    readers: OriginalReaders,
) -> Result<()> {
    let sealed = verify_original_seal(row, request, readers);
    finish_archive(sealed, || verify_receipt(row, request, receipt)).map(drop)
}

/// Whether a row proves the commit whose answer was lost.
// formal: core — Accept an admission by its bound original and a release only by the same receipt. | BSON and the application's Sandbox reader | The archive is bound to the request first. | rules::confirms_archive_commit
pub fn commit_stands(
    row: &Document,
    request: &Request,
    bytes: &[u8],
    verified: Option<&RetirementArchiveReceipt>,
    readers: OriginalReaders,
) -> Result<()> {
    let parent = accepted(row, request, bytes, readers)?;
    let gate = parent.lifecycle.retirement_archive.as_ref();
    let kept = gate.and_then(|gate| gate.verified.as_ref());
    if confirms_archive_commit(
        verified.map(CommitReceipt::from),
        kept.map(CommitReceipt::from),
    ) {
        Ok(())
    } else {
        Err(REFUSED)
    }
}
