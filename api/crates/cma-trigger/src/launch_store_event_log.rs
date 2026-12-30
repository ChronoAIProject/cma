use cma_kit_mongo::signed;
use futures_util::TryStreamExt;
use layer2_core::ids::LaunchId;
use layer2_core::trigger_domain::{Launch, LaunchEvent, LaunchStoreError, MAX_LAUNCH_EVENT_LIMIT};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};

use crate::launch_store_documents::read_event;
use crate::launch_store_event_log_rules::{
    check_event_row, event_history_count_matches, event_page_count, event_page_limit_valid,
    event_readback_index, EventRowError,
};
use crate::launch_store_validation_rules::next_launch_event;

pub enum ReadError {
    Domain(LaunchStoreError),
    Driver(mongodb::error::Error),
}

pub async fn events(
    events: &Collection<Document>,
    id: &LaunchId,
    head: u64,
    after: u64,
    limit: u16,
    session: &mut ClientSession,
) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    validate_limit(limit)?;
    let count = event_page_count(head, after, limit).ok_or(LaunchStoreError::InvalidCursor)?;
    let mut cursor = events
        .find(doc! {
            "launch_id": id.as_str(),
            "seq": { "$gt": storage_integer(after, "Launch event cursor")? },
        })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .limit(i64::from(limit))
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut rows = Vec::with_capacity(count as usize);
    while let Some(document) = cursor
        .stream(&mut *session)
        .try_next()
        .await
        .map_err(unavailable)?
    {
        rows.push(read_event(&document)?);
    }
    let first = next_launch_event(after).ok_or_else(|| corrupt("Launch event sequence overflow"))?;
    validate_slice(&rows, id, first, count as usize)?;
    Ok(rows)
}

pub async fn verify_snapshot(
    events: &Collection<Document>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), LaunchStoreError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(unavailable)?;
    let rows = decode(&documents)?;
    validate_complete(&rows, launch)
}

pub async fn verify_in_session(
    events: &Collection<Document>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), ReadError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(ReadError::Driver)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(ReadError::Driver)?;
    let rows = decode(&documents).map_err(ReadError::Domain)?;
    validate_complete(&rows, launch).map_err(ReadError::Domain)
}

pub async fn exists_in_session(
    events: &Collection<Document>,
    id: &LaunchId,
    session: &mut ClientSession,
) -> Result<bool, ReadError> {
    events
        .find_one(doc! { "launch_id": id.as_str() })
        .projection(doc! { "_id": 1_i32 })
        .session(session)
        .await
        .map(|row| row.is_some())
        .map_err(ReadError::Driver)
}

pub async fn snapshot_matches(
    events: &Collection<Document>,
    launch: &Launch,
    expected: &[LaunchEvent],
    session: &mut ClientSession,
) -> Result<bool, LaunchStoreError> {
    let mut cursor = events
        .find(doc! { "launch_id": launch.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .sort(doc! { "seq": 1_i32 })
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<Document>>()
        .await
        .map_err(unavailable)?;
    let rows = decode(&documents)?;
    if validate_complete(&rows, launch).is_err() {
        return Ok(false);
    }
    for expected in expected {
        let Some(index) = event_readback_index(expected.seq, rows.len()) else {
            return Ok(false);
        };
        let actual = &rows[index];
        if actual != expected {
            return Err(corrupt("Launch event sequence contains conflicting data"));
        }
    }
    Ok(true)
}

fn decode(documents: &[Document]) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
    documents.iter().map(read_event).collect()
}

fn validate_complete(rows: &[LaunchEvent], launch: &Launch) -> Result<(), LaunchStoreError> {
    let count = usize::try_from(launch.event_head)
        .map_err(|_| corrupt("Launch event head exceeds this server's address space"))?;
    validate_slice(rows, &launch.id, 1, count)
}

fn validate_slice(
    rows: &[LaunchEvent],
    id: &LaunchId,
    first: u64,
    expected_count: usize,
) -> Result<(), LaunchStoreError> {
    if !event_history_count_matches(rows.len(), expected_count) {
        return Err(corrupt("Launch event history has a gap or orphan row"));
    }
    for (offset, event) in rows.iter().enumerate() {
        check_event_row(
            first,
            offset as u64,
            id.as_str(),
            event.launch_id.as_str(),
            event.seq,
        )
        .map_err(|error| match error {
            EventRowError::SequenceOverflow => corrupt("Launch event sequence overflow"),
            EventRowError::Noncontiguous => corrupt("Launch event history is not contiguous"),
        })?;
    }
    Ok(())
}

pub fn validate_limit(limit: u16) -> Result<(), LaunchStoreError> {
    if event_page_limit_valid(limit, MAX_LAUNCH_EVENT_LIMIT) {
        Ok(())
    } else {
        Err(LaunchStoreError::InvalidCursor)
    }
}

fn storage_integer(value: u64, field: &str) -> Result<i64, LaunchStoreError> {
    signed(value, field).map_err(corrupt)
}

fn corrupt(detail: impl Into<String>) -> LaunchStoreError {
    LaunchStoreError::Corrupt(detail.into())
}

fn unavailable(error: impl std::fmt::Display) -> LaunchStoreError {
    LaunchStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::trigger_domain::LaunchEventKind;

    fn event(seq: u64) -> LaunchEvent {
        LaunchEvent {
            launch_id: LaunchId("lch_one".into()),
            seq,
            appended_at: "2026-09-05T00:00:00Z".into(),
            kind: LaunchEventKind::Created,
        }
    }

    #[test]
    fn slices_reject_gaps_or_rows_above_the_head() {
        assert!(validate_slice(&[event(1), event(2)], &LaunchId("lch_one".into()), 1, 2).is_ok());
        assert!(validate_slice(&[event(1), event(3)], &LaunchId("lch_one".into()), 1, 2).is_err());
        assert!(validate_slice(&[event(1), event(2)], &LaunchId("lch_one".into()), 1, 1).is_err());
    }
}
