//! Hold damaged retained Sandboxes in place for operator repair.

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    ClientSession, Collection,
};
use sha2::{Digest, Sha256};

use crate::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::envelope;

pub mod rules;
use rules::{
    first_look, marks_one_row, quarantine_step, recheck, Checked, CurrentRow, FirstLook, Kept,
    QuarantineEnd, QuarantineStage, QuarantineStep,
};

pub const FIELD: &str = "retained_sandbox_quarantine";

// formal: blocked — Tell whether a row carries the mark. | BSON Document | A mark of any type counts. No choice here. | sandbox_quarantine::a_marked_row_is_never_selected
pub fn contains(row: &Document) -> bool {
    row.contains_key(FIELD)
}

// formal: blocked — Add the absence of the mark to a filter. | BSON Document | No choice here. | sandbox_quarantine::a_marked_row_is_never_selected
pub fn exclude(mut filter: Document) -> Document {
    filter.insert(FIELD, doc! {"$exists": false});
    filter
}

/// The parts of the caller: the row decoder, the claim of an account erasure and the reports.
#[derive(Clone, Copy)]
pub struct QuarantineParts {
    /// Decode a complete Sandbox row.
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    /// The field that an account erasure claims a row with.
    pub claim_field: &'static str,
    /// Add the absence of that claim to a filter.
    pub without_claim: fn(Document) -> Document,
    /// Report a row that stays in place without a mark.
    pub log_held_document: fn(&str, Option<&Bson>),
    /// Report a driver failure. The flag tells that the write can be stored.
    pub report_failure: fn(&Error, bool),
    /// Report that every attempt was lost to another writer.
    pub report_contention: fn(),
}

/// The cursor establishes the candidate. Decode again in the write transaction
/// so a concurrent repair cannot be mistaken for the corrupt snapshot.
// formal: core — Serve a healthy row, pass over a marked one and recheck a damaged one. | BSON Document | The caller's decoder tells which row is healthy. | sandbox_quarantine::rules::first_look
pub async fn retained(
    rows: &Collection<Document>,
    row: Document,
    parts: QuarantineParts,
) -> Result<Option<Sandbox>, String> {
    match first_look(contains(&row), (parts.read_sandbox)(&row).ok()) {
        FirstLook::Held => Ok(None),
        FirstLook::Healthy(sandbox) => Ok(Some(sandbox)),
        FirstLook::Damaged => quarantine(rows, &row, parts).await,
    }
}

// formal: core — Repeat a lost attempt a bounded number of times, and report how the last one ended. | MongoDB driver, tracing and metrics | A row without an identity is refused before the first attempt. Five lost attempts are reported as contention. | sandbox_quarantine::rules::quarantine_step
async fn quarantine(
    rows: &Collection<Document>,
    row: &Document,
    parts: QuarantineParts,
) -> Result<Option<Sandbox>, String> {
    let id = row
        .get("_id")
        .ok_or("retained Sandbox is missing its Mongo identity")?;
    let identity_hash = format!("{:x}", Sha256::digest(id.to_string().as_bytes()));
    let marker =
        doc! {"reason": "invalid_retained_sandbox", "detected_at": layer2_core::now_rfc3339()};
    for _ in 0..TRANSACTION_ATTEMPTS {
        let end = quarantine_once(rows, id, &marker, parts).await;
        match quarantine_step(end) {
            QuarantineStep::Again => {}
            QuarantineStep::Kept(Kept::Gone) => return Ok(None),
            QuarantineStep::Kept(Kept::Healthy(sandbox)) => return Ok(Some(sandbox)),
            QuarantineStep::Kept(Kept::Unknown) => {
                (parts.log_held_document)("sandboxes", Some(id));
                return Ok(None);
            }
            QuarantineStep::Kept(Kept::Claimed) => {
                // A claimed hierarchy may already have lost descendants. Leave
                // the operation intact and report this as a distinct repair case.
                tracing::error!(
                    alert = "CmaClaimedSandboxQuarantineDeferred",
                    sandbox_identity_sha256 = %identity_hash,
                    "retained Sandbox needs repair during account erasure"
                );
                metrics::counter!("cma_claimed_sandbox_quarantine_deferred_total").increment(1);
                return Ok(None);
            }
            QuarantineStep::Marked => {
                // Never put the original BSON, owner, or decoder output into telemetry.
                tracing::error!(
                    alert = "CmaRetainedSandboxQuarantined",
                    sandbox_identity_sha256 = %identity_hash,
                    "retained Sandbox quarantined during startup"
                );
                metrics::counter!("cma_retained_sandbox_quarantines_total").increment(1);
                return Ok(None);
            }
            QuarantineStep::Refused {
                text,
                can_be_stored,
                error,
            } => {
                (parts.report_failure)(&error, can_be_stored);
                return Err(text.into());
            }
        }
    }
    (parts.report_contention)();
    Err("retained Sandbox changed during quarantine".into())
}

// formal: core — Read the row again in its own transaction and mark it only when it is still damaged. | MongoDB driver | Every other end aborts the transaction. An error of the abort call is ignored, as before. | sandbox_quarantine::rules::recheck
async fn quarantine_once(
    rows: &Collection<Document>,
    id: &Bson,
    marker: &Document,
    parts: QuarantineParts,
) -> QuarantineEnd<Sandbox, Error> {
    let mut session = match rows.client().start_session().await {
        Ok(session) => session,
        Err(error) => return driver_failure(QuarantineStage::Session, error),
    };
    if let Err(error) = start_transaction(&mut session).await {
        return driver_failure(QuarantineStage::Begin, error);
    }
    let identity = doc! {"_id": {"$eq": id}};
    let unmarked = exclude(identity);
    let current = match rows.find_one(unmarked.clone()).session(&mut session).await {
        Ok(current) => current,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return driver_failure(QuarantineStage::Recheck, error);
        }
    };
    let facts = current.as_ref().map(|row| current_row(row, parts));
    match recheck(facts) {
        Checked::Kept(kept) => {
            let _ = session.abort_guarded().await;
            QuarantineEnd::Kept(kept)
        }
        Checked::Damaged => {
            let unclaimed = (parts.without_claim)(unmarked);
            mark_row(rows, &mut session, unclaimed, marker).await
        }
    }
}

// formal: blocked — Read what the recheck decides on. | BSON Document and the caller's decoder | An older reader cannot establish corruption in an unknown envelope, so that fact is separate. No choice here. | sandbox_quarantine::a_kept_row_ends_its_transaction_without_a_write
fn current_row(row: &Document, parts: QuarantineParts) -> CurrentRow<Sandbox> {
    CurrentRow {
        known: envelope::require(row).is_ok(),
        healthy: (parts.read_sandbox)(row).ok(),
        claimed: row.contains_key(parts.claim_field),
    }
}

// formal: core — Write the mark and commit it only when exactly this row took it. | MongoDB driver | The filter refuses a row that was marked or claimed meanwhile. Every other end aborts. | sandbox_quarantine::rules::marks_one_row
async fn mark_row(
    rows: &Collection<Document>,
    session: &mut ClientSession,
    filter: Document,
    marker: &Document,
) -> QuarantineEnd<Sandbox, Error> {
    let update = doc! {"$set": { (FIELD): marker }};
    let written = rows.update_one(filter, update).session(&mut *session).await;
    let end = match written {
        Ok(result) if marks_one_row(result.matched_count) => {
            return QuarantineEnd::Sent(commit_transaction(session).await);
        }
        Ok(_) => QuarantineEnd::Unmatched,
        Err(error) => driver_failure(QuarantineStage::Write, error),
    };
    let _ = session.abort_guarded().await;
    end
}

// formal: blocked — Keep the stage, the error and the driver's own label of a failure. | MongoDB driver | No choice here. | sandbox_quarantine::a_failure_keeps_its_stage_and_the_label_of_the_driver
fn driver_failure<S>(stage: QuarantineStage, error: Error) -> QuarantineEnd<S, Error> {
    QuarantineEnd::Failed {
        stage,
        transient: is_transient(&error),
        error,
    }
}
