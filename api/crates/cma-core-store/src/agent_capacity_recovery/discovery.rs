//! Frozen format-2 keyset discovery. Candidates grant no execution authority.
use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::sandbox::agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest};
use mongodb::{
    bson::{self, doc, Document},
    options::{Collation, Hint},
};

use super::observations::{Observation, Phase};
use crate::CoreStore;

mod agent;
pub use agent::page as for_agent;
pub mod rules;
pub use rules::Stream;
use rules::{
    candidate_due, page_has_room, position_advances, seek_accepted, stream_fields,
    CandidateRequest, CandidateRow, SeekPoint,
};

/// The most candidates in one page.
pub const PAGE_SIZE: u32 = 32;

#[derive(Debug, Clone)]
pub struct Cursor {
    stream: Stream,
    at: String,
    key: String,
}

pub struct Page {
    pub requests: Vec<RecoveryRequest>,
    pub next: Option<Cursor>,
}

// formal: core — Return one ordered page of due candidates and the position of a full page. | adapter | Read at most 32 projected rows by the stream's index and stop at the first invalid row. | agent_capacity_recovery::discovery::rules::position_advances
pub async fn page(
    store: &CoreStore,
    stream: Stream,
    after: Option<&Cursor>,
    now: &str,
) -> Result<Page, RecoveryError> {
    let query_phase = match stream {
        Stream::Admitted => Phase::AdmittedQuery,
        Stream::ExpiredLease => Phase::ExpiredQuery,
    };
    let mut observed = Observation::new(query_phase);
    let (phase, field, hint) = stream_fields(stream);
    let filter = filter(stream, after, now).inspect_err(|_| observed.invalid())?;
    let mut rows = store
        .capacity_recovery_rows()
        .find(filter)
        .sort(doc! {field: 1, "_id": 1})
        .hint(Hint::Name(hint.into()))
        .collation(Collation::builder().locale("simple").build())
        .projection(doc! {"_id": 1, "format_version": 1, "agent_id": 1,
        "work.request": 1, "work.revision": 1, "work.phase": 1,
        "work.ready_at": 1, "work.lease": 1})
        // Negative limit requests one bounded batch. The driver serializes its
        // absolute value with singleBatch:true, preserving wire batchSize32
        // instead of incrementing an equal positive limit/batch pair to33.
        .limit(-i64::from(PAGE_SIZE))
        .batch_size(PAGE_SIZE)
        .max_time(Duration::from_millis(1000))
        .await
        .map_err(|error| observed.driver(&error))?;
    let mut requests = Vec::with_capacity(PAGE_SIZE as usize);
    let mut next = None;
    loop {
        observed.phase(query_phase);
        let Some(row) = rows
            .try_next()
            .await
            .map_err(|error| observed.driver(&error))?
        else {
            break;
        };
        observed.phase(Phase::CandidateValidation);
        if !page_has_room(requests.len()) {
            observed.invalid();
            return Err(RecoveryError::InvalidEvidence);
        }
        let (request, cursor) =
            candidate(&row, stream, phase, now).inspect_err(|_| observed.invalid())?;
        let previous = next
            .as_ref()
            .or(after)
            .map(|previous: &Cursor| (previous.at.as_bytes(), previous.key.as_bytes()));
        if !position_advances(previous, cursor.at.as_bytes(), cursor.key.as_bytes()) {
            observed.invalid();
            return Err(RecoveryError::InvalidEvidence);
        }
        requests.push(request);
        next = Some(cursor);
    }
    if page_has_room(requests.len()) {
        next = None;
    }
    observed.complete();
    Ok(Page { requests, next })
}

// formal: core — Build the bounded due filter only for an accepted start position. | library type | Parse both times and borrow the cursor key. | agent_capacity_recovery::discovery::rules::seek_accepted
fn filter(stream: Stream, after: Option<&Cursor>, now: &str) -> Result<Document, RecoveryError> {
    let point = after.map(|after| SeekPoint {
        stream: after.stream,
        at_seconds: layer2_core::seconds_from_rfc3339(&after.at),
        key: after.key.as_bytes(),
    });
    if !seek_accepted(layer2_core::seconds_from_rfc3339(now), stream, point) {
        return Err(RecoveryError::InvalidEvidence);
    }
    let (phase, field, _) = stream_fields(stream);
    let mut filter = doc! {"format_version": 2_i64, "work.phase": phase,
    field: {"$lte": now}};
    if let Some(after) = after {
        // Each seek carries its equality prefix and due-time bound. Factoring
        // these outside $or lets Mongo filter the cursor after fetching earlier
        // pages, so examined work grows with history despite the result limit.
        filter = doc! {"$or": [
            {"format_version": 2_i64, "work.phase": phase,
                field: {"$gt": &after.at, "$lte": now}},
            {"format_version": 2_i64, "work.phase": phase,
                field: {"$eq": &after.at, "$lte": now}, "_id": {"$gt": &after.key}},
        ]};
    }
    Ok(filter)
}

// formal: core — Accept one stored row only as a due candidate of its own request. | library type | Decode the request and borrow the stored identity, phase and due time. | agent_capacity_recovery::discovery::rules::candidate_due
fn candidate(
    row: &Document,
    stream: Stream,
    phase: &str,
    now: &str,
) -> Result<(RecoveryRequest, Cursor), RecoveryError> {
    let invalid = |_| RecoveryError::InvalidEvidence;
    let work = row.get_document("work").map_err(invalid)?;
    let request: RecoveryRequest =
        bson::deserialize_from_document(work.get_document("request").map_err(invalid)?.clone())
            .map_err(|_| RecoveryError::InvalidEvidence)?;
    request.validate()?;
    let key = request.key()?;
    let at = match stream {
        Stream::Admitted => work.get_str("ready_at").map_err(invalid)?,
        Stream::ExpiredLease => work
            .get_document("lease")
            .map_err(invalid)?
            .get_str("expires_at")
            .map_err(invalid)?,
    };
    if !candidate_due(
        &CandidateRequest {
            key: &key,
            agent: request.agent_id.as_str(),
        },
        &stored_row(row, work),
        phase,
        at.as_bytes(),
        layer2_core::seconds_from_rfc3339(at),
        now.as_bytes(),
    ) {
        return Err(RecoveryError::InvalidEvidence);
    }
    Ok((
        request,
        Cursor {
            stream,
            at: at.into(),
            key,
        },
    ))
}

// formal: blocked — Borrow the stored identity fields; a missing or differently typed field is absent. | BSON typed readers | Each reader yields the typed value or nothing; the candidate rule judges every field. | recovery_discovery::a_candidate_names_its_own_request
fn stored_row<'a>(row: &'a Document, work: &'a Document) -> CandidateRow<'a> {
    CandidateRow {
        format: row.get_i64("format_version").ok(),
        key: row.get_str("_id").ok(),
        agent: row.get_str("agent_id").ok(),
        phase: work.get_str("phase").ok(),
        revision: work.get_i64("revision").ok(),
    }
}

#[cfg(test)]
mod tests;
