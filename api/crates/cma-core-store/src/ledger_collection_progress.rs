//! One bounded progress/retention marker per parent, updated with the parent CAS.
use layer2_core::{
    sandbox::{
        store::{
            ledger_collection::{LedgerCollectorMutation, LedgerCollectorProgressV1},
            SandboxStoreError,
        },
        Sandbox,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use crate::{agent_access_requests::worker_rules::exactly_one_match, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::{record_bson, signed};
use rules::{
    hold_step, progress_changes, retention_held, starts_collection, usable_marker, HoldStep,
    MarkerRefusal, ProgressStart, StoredMarker,
};

#[doc(hidden)]
pub mod rules;

pub const MARKER: &str = "ledger_collection_v1";

/// The application's Sandbox rows, their decoder and the two filters it adds.
pub trait LedgerParents: Sync {
    fn sandboxes(&self) -> &Collection<Document>;
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError>;
    /// Accept every envelope version that the application can read.
    fn query(filter: Document) -> Document;
    /// Match only a parent that no account erasure has claimed.
    fn without_claim(filter: Document) -> Document;
}

/// A completed collection group is not acknowledgement of the final home
/// transition. C/A must supply that later release integration. Unknown or
/// malformed markers retain authority; missing data never invents a tombstone.
// formal: core — Keep a marked parent, and one whose home is not released. | Application's Sandbox decoder | Look at the marker first and decode the Sandbox only without one. | ledger_collection_progress::rules::retention_held
pub fn retention_required<P: LedgerParents>(
    document: &Document,
) -> Result<bool, SandboxStoreError> {
    retention_held(document.contains_key(MARKER), || {
        let sandbox = P::read_sandbox(document)?;
        Ok(sandbox.lifecycle.home.as_ref().map(|home| home.released))
    })
}

// formal: blocked — Name the stored marker by its decoded value. | BSON decoder | Decided by usable_marker from this view. | ledger_collection_progress::a_stored_marker_is_absent_malformed_or_decoded
#[doc(hidden)]
pub fn stored_marker(document: &Document) -> StoredMarker<LedgerCollectorProgressV1> {
    match document.get(MARKER) {
        None => StoredMarker::Absent,
        Some(raw) => match mongodb::bson::deserialize_from_bson(raw.clone()) {
            Ok(value) => StoredMarker::Decoded(value),
            Err(_) => StoredMarker::Malformed,
        },
    }
}

// formal: core — Read an absent marker, or one that is valid. | BSON decoder | Refuse a malformed marker and an invalid one with their own words. | ledger_collection_progress::rules::usable_marker
#[doc(hidden)]
pub fn read(document: &Document) -> Result<Option<LedgerCollectorProgressV1>, SandboxStoreError> {
    usable_marker(stored_marker(document), LedgerCollectorProgressV1::validate)
        .map_err(marker_refusal)
}

// formal: blocked — Say why a marker is refused. | Domain error | Two refusals with one text each. | ledger_collection_progress::a_marker_refusal_keeps_its_words
fn marker_refusal(refusal: MarkerRefusal) -> SandboxStoreError {
    SandboxStoreError::Corrupt(match refusal {
        MarkerRefusal::Malformed => "ledger collection progress is malformed".into(),
        MarkerRefusal::Invalid => "ledger collection progress is invalid".into(),
    })
}

// formal: core — Read the marker of one existing Sandbox. | MongoDB driver | Decode the Sandbox before its marker. | ledger_collection_progress::rules::usable_marker
pub async fn progress<P: LedgerParents>(
    parents: &P,
    sandbox: &SandboxId,
) -> Result<Option<LedgerCollectorProgressV1>, SandboxStoreError> {
    let document = parents
        .sandboxes()
        .find_one(doc! {"_id":sandbox.as_str()})
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    P::read_sandbox(&document)?;
    read(&document)
}

// formal: core — Hold a parent only with a first progress. | Domain progress check | Refuse before the first read. | ledger_collection_progress::rules::starts_collection
pub async fn retain<P: LedgerParents>(
    parents: &P,
    sandbox: &SandboxId,
    expected_sandbox_revision: u64,
    initial: LedgerCollectorProgressV1,
) -> Result<(), SandboxStoreError> {
    if !starts_collection(&progress_start(&initial)) {
        return Err(SandboxStoreError::Conflict);
    }
    let filter = P::without_claim(parent_filter(sandbox, expected_sandbox_revision)?);
    let document = parent_at(parents, filter.clone()).await?;
    hold(parents, filter, read(&document)?.as_ref(), &initial).await
}

// formal: no decision — Project what a first progress must have. | Domain progress type | Copy the numbers and the presence of every later field.
#[doc(hidden)]
pub fn progress_start(initial: &LedgerCollectorProgressV1) -> ProgressStart {
    ProgressStart {
        valid: initial.validate(),
        revision: initial.revision,
        fence: initial.lease.fence,
        sweep: initial.sweep,
        pending: initial.pending.is_some(),
        page: initial.page.is_some(),
        cursor: initial.cursor.is_some(),
        acknowledged: initial.last_ack_sha256.is_some(),
        complete: initial.complete,
    }
}

// formal: core — Write the first marker, or keep exactly the same one. | MongoDB driver | Bind the write to the same parent without a marker. | ledger_collection_progress::rules::hold_step
async fn hold<P: LedgerParents>(
    parents: &P,
    mut filter: Document,
    current: Option<&LedgerCollectorProgressV1>,
    initial: &LedgerCollectorProgressV1,
) -> Result<(), SandboxStoreError> {
    let same = <LedgerCollectorProgressV1 as PartialEq>::eq;
    match hold_step(current, initial, same) {
        HoldStep::Kept => Ok(()),
        HoldStep::Conflict => Err(SandboxStoreError::Conflict),
        HoldStep::Write => {
            filter.insert(MARKER, doc! {"$exists":false});
            // This write conflicts with the purge transaction's final parent delete.
            // Do not write retention in a disjoint collection (snapshot write skew).
            set_marker(parents, filter, initial).await
        }
    }
}

// formal: core — Write the next progress only when it differs. | Domain progress transitions | Bind the write to the parent and progress that were read. | ledger_collection_progress::rules::progress_changes
pub async fn update<P: LedgerParents>(
    parents: &P,
    sandbox: &SandboxId,
    expected_sandbox_revision: u64,
    expected_progress_revision: u64,
    mutation: LedgerCollectorMutation,
) -> Result<LedgerCollectorProgressV1, SandboxStoreError> {
    let mut filter = parent_filter(sandbox, expected_sandbox_revision)?;
    filter.insert(
        format!("{MARKER}.revision"),
        signed(expected_progress_revision, "collector revision")
            .map_err(SandboxStoreError::Corrupt)?,
    );
    let document = parent_at(parents, filter.clone()).await?;
    let current = read(&document)?.ok_or(SandboxStoreError::Conflict)?;
    let next = current
        .apply(mutation)
        .map_err(|_| SandboxStoreError::Conflict)?;
    if progress_changes(
        &next,
        &current,
        <LedgerCollectorProgressV1 as PartialEq>::eq,
    ) {
        set_marker(parents, filter, &next).await?;
    }
    Ok(next)
}

// formal: blocked — Read the matching parent and decode it. | MongoDB driver | Report another or an absent parent as a conflict. | ledger_collection_progress::an_unread_parent_is_never_held_or_changed
async fn parent_at<P: LedgerParents>(
    parents: &P,
    filter: Document,
) -> Result<Document, SandboxStoreError> {
    let document = parents
        .sandboxes()
        .find_one(P::query(filter))
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::Conflict)?;
    P::read_sandbox(&document)?;
    Ok(document)
}

// formal: core — Accept the write of exactly one parent. | MongoDB driver | Set the whole marker with the parent CAS. | agent_access_requests::worker_rules::exactly_one_match
async fn set_marker<P: LedgerParents>(
    parents: &P,
    filter: Document,
    progress: &LedgerCollectorProgressV1,
) -> Result<(), SandboxStoreError> {
    let mut fields = Document::new();
    fields.insert(
        MARKER,
        record_bson(progress).map_err(SandboxStoreError::Corrupt)?,
    );
    let outcome = parents
        .sandboxes()
        .update_one(P::query(filter), doc! {"$set":fields})
        .await
        .map_err(unavailable)?;
    if !exactly_one_match(outcome.matched_count) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: blocked — Name one parent at its expected revision. | BSON | Refuse a revision above the signed range. | ledger_collection_progress::an_unread_parent_is_never_held_or_changed
fn parent_filter(sandbox: &SandboxId, revision: u64) -> Result<Document, SandboxStoreError> {
    Ok(
        doc! {"_id":sandbox.as_str(),"document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "revision":signed(revision,"collector parent revision").map_err(SandboxStoreError::Corrupt)?},
    )
}

// formal: no decision — Hide the driver's error.
fn unavailable(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("ledger collection progress is unavailable".into())
}
