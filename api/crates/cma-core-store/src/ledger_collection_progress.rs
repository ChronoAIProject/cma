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

use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_stop_evidence::rules::required_value, DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::{record_bson, signed};
use rules::{
    hold_step, progress_changes, retention_held, starts_collection, usable_marker, HoldStep,
    MarkerRefusal, ProgressStart, StoredMarker,
};

#[doc(hidden)]
pub mod rules;

pub const MARKER: &str = "ledger_collection_v1";

/// The application's validated Sandbox decoder.
pub type ReadSandbox = fn(&Document) -> Result<Sandbox, SandboxStoreError>;
/// A condition that the application adds to a filter of its Sandbox rows.
pub type Narrow = fn(Document) -> Document;

/// A completed collection group is not acknowledgement of the final home
/// transition. C/A must supply that later release integration. Unknown or
/// malformed markers retain authority; missing data never invents a tombstone.
// formal: core — Keep a marked parent, and one whose home is not released. | Application's Sandbox decoder | Look at the marker first and decode the Sandbox only without one. | ledger_collection_progress::rules::retention_held
pub fn retention_required(
    document: &Document,
    read_sandbox: ReadSandbox,
) -> Result<bool, SandboxStoreError> {
    retention_held(document.contains_key(MARKER), || {
        let sandbox = read_sandbox(document)?;
        Ok(sandbox.lifecycle.home.as_ref().map(|home| home.released))
    })
}

#[doc(hidden)]
// formal: blocked — Name the stored marker by its decoded value. | BSON decoder | Decided by usable_marker from this view. | ledger_collection_progress::a_stored_marker_is_absent_malformed_or_decoded
pub fn stored_marker(document: &Document) -> StoredMarker<LedgerCollectorProgressV1> {
    match document.get(MARKER) {
        None => StoredMarker::Absent,
        Some(raw) => match mongodb::bson::deserialize_from_bson(raw.clone()) {
            Ok(value) => StoredMarker::Decoded(value),
            Err(_) => StoredMarker::Malformed,
        },
    }
}

#[doc(hidden)]
// formal: core — Read an absent marker, or one that is valid. | BSON decoder | Refuse a malformed marker and an invalid one with their own words. | ledger_collection_progress::rules::usable_marker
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
pub async fn progress(
    sandboxes: &Collection<Document>,
    read_sandbox: ReadSandbox,
    sandbox: &SandboxId,
) -> Result<Option<LedgerCollectorProgressV1>, SandboxStoreError> {
    let document = sandboxes
        .find_one(doc! {"_id":sandbox.as_str()})
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    read_sandbox(&document)?;
    read(&document)
}

/// `query` accepts every envelope version that the application can read.
/// `without_claim` matches only a parent that no account erasure has claimed.
// formal: core — Hold a parent only with a first progress. | Domain progress check | Refuse before the first read. | ledger_collection_progress::rules::starts_collection
pub async fn retain(
    sandboxes: &Collection<Document>,
    read_sandbox: ReadSandbox,
    [query, without_claim]: [Narrow; 2],
    sandbox: &SandboxId,
    expected_sandbox_revision: u64,
    initial: LedgerCollectorProgressV1,
) -> Result<(), SandboxStoreError> {
    if !starts_collection(
        &initial,
        LedgerCollectorProgressV1::validate,
        progress_start,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let filter = without_claim(parent_filter(sandbox, expected_sandbox_revision)?);
    let document = parent_at(sandboxes, read_sandbox, query, filter.clone()).await?;
    hold(
        sandboxes,
        query,
        filter,
        read(&document)?.as_ref(),
        &initial,
    )
    .await
}

#[doc(hidden)]
// formal: no decision — Project what a first progress must have. | Domain progress type | Copy the numbers and the presence of every later field.
pub fn progress_start(initial: &LedgerCollectorProgressV1) -> ProgressStart {
    ProgressStart {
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
async fn hold(
    sandboxes: &Collection<Document>,
    query: Narrow,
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
            set_marker(sandboxes, query, filter, initial).await
        }
    }
}

// formal: core — Write the next progress only when it differs. | Domain progress transitions | Bind the write to the parent and progress that were read. | ledger_collection_progress::rules::progress_changes
pub async fn update(
    sandboxes: &Collection<Document>,
    read_sandbox: ReadSandbox,
    query: Narrow,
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
    let document = parent_at(sandboxes, read_sandbox, query, filter.clone()).await?;
    let current = read(&document)?.ok_or(SandboxStoreError::Conflict)?;
    let next = current
        .apply(mutation)
        .map_err(|_| SandboxStoreError::Conflict)?;
    if progress_changes(
        &next,
        &current,
        <LedgerCollectorProgressV1 as PartialEq>::eq,
    ) {
        set_marker(sandboxes, query, filter, &next).await?;
    }
    Ok(next)
}

// formal: core — Read the matching parent and decode it. | MongoDB driver | Another or an absent parent is a conflict. | agent_stop_evidence::rules::required_value
async fn parent_at(
    sandboxes: &Collection<Document>,
    read_sandbox: ReadSandbox,
    query: Narrow,
    filter: Document,
) -> Result<Document, SandboxStoreError> {
    let document = sandboxes
        .find_one(query(filter))
        .await
        .map_err(unavailable)?;
    let document = required_value(document, SandboxStoreError::Conflict)?;
    read_sandbox(&document)?;
    Ok(document)
}

// formal: core — Accept the write of exactly one parent. | MongoDB driver | Set the whole marker with the parent CAS. | agent_access_requests::worker_rules::exactly_one_match
async fn set_marker(
    sandboxes: &Collection<Document>,
    query: Narrow,
    filter: Document,
    progress: &LedgerCollectorProgressV1,
) -> Result<(), SandboxStoreError> {
    let mut fields = Document::new();
    fields.insert(
        MARKER,
        record_bson(progress).map_err(SandboxStoreError::Corrupt)?,
    );
    let outcome = sandboxes
        .update_one(query(filter), doc! {"$set":fields})
        .await
        .map_err(unavailable)?;
    if !exactly_one_match(outcome.matched_count) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: blocked — Select one parent at its expected revision. | BSON and MongoDB filter | The server matches the id, format and revision. A revision above the signed range is refused as corrupt. | collector_two_workers_use_parent_and_progress_cas_and_preserve_restart_identity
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
