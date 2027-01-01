//! Read Sandbox events back: the whole history, one page, or one exact event.
use super::event_append::EventAppendError;
use super::event_records::{event_id, read_event};
use super::event_rules::confirm_snapshot_event;
use super::records::{signed, unsigned};
use crate::CoreStore;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::SandboxEvent;
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::options::{IndexOptions, ReadConcern};
use mongodb::{ClientSession, IndexModel};

pub mod rules;
use rules::{
    event_head_reached, event_history_step, event_page_length, event_page_limit, event_page_row,
};

/// Accept the versioned Sandbox row that records the last sequence.
pub type RequireEventParent = fn(&Document) -> Result<(), String>;

/// A page that has rows: its cursor, the recorded head and the requested limit.
pub struct SandboxEventPage {
    after: u64,
    last_seq: u64,
    limit: u16,
    range: (i64, i64),
}

/// One event per Sandbox and sequence.
// formal: no decision — Name the literal unique index of the event stream.
pub fn event_sequence_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "sandbox_id": 1, "seq": 1 })
        .options(
            IndexOptions::builder()
                .name("sandbox_events_sequence".to_string())
                .unique(true)
                .build(),
        )
        .build()
}

// formal: no decision — Keep the existing unavailable error of the event stream.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Decode one row inside the existing trace span.
fn decoded(
    row: impl FnOnce() -> mongodb::error::Result<Document>,
) -> mongodb::error::Result<Document> {
    tracing::debug_span!(target: "cma.agent_inventory", "bson_decode").in_scope(row)
}

// formal: blocked — Take the recorded head of an accepted row through the shared unsigned reader. | BSON Document | A missing, foreign or negative head is corrupt. | measured_event_pages_and_validation_keep_gaps_fail_closed
fn event_head(row: &Document, require: RequireEventParent) -> Result<u64, SandboxStoreError> {
    require(row).map_err(SandboxStoreError::Corrupt)?;
    row.get_i64("last_seq")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt))
}

// formal: core — Confirm the exact stored event, or report another event at its sequence. | sandbox_storage::event_rules::confirm_snapshot_event
fn confirmed(
    found: Option<Document>,
    expected: &SandboxEvent,
) -> Result<Option<SandboxEvent>, SandboxStoreError> {
    let observed = found.as_ref().map(read_event).transpose()?;
    confirm_snapshot_event(observed, expected, SandboxEvent::eq)
        .map_err(|_| SandboxStoreError::SequenceConflict)
}

/// A page holds every row it can: the exact number, each with the next sequence.
// formal: core — Require the exact row count of the page before the sequence of each row. | sandbox_storage::event_reads::rules::event_page_row
pub fn verify_contiguous(
    after: u64,
    last_seq: u64,
    limit: u16,
    events: &[SandboxEvent],
) -> Result<(), SandboxStoreError> {
    if events.len() as u64 != event_page_length(after, last_seq, limit) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    for (offset, event) in events.iter().enumerate() {
        if !event_page_row(after, offset as u64, event.seq) {
            return Err(SandboxStoreError::SequenceConflict);
        }
    }
    Ok(())
}

impl CoreStore {
    /// Read the whole history of a Sandbox. `observe` receives the size of every row, also of one that cannot be decoded.
    // formal: core — Accept only the next sequence within the recorded head, and end exactly on that head. | sandbox_storage::event_reads::rules::event_history_step
    pub async fn validate_sandbox_events_in(
        &self,
        sandbox_id: &SandboxId,
        last_seq: u64,
        session: &mut ClientSession,
        mut observe: impl FnMut(usize) + Send,
    ) -> Result<(), EventAppendError> {
        let conflict = || EventAppendError::Domain(SandboxStoreError::SequenceConflict);
        let mut cursor = self
            .sandbox_events()
            .find(doc! { "sandbox_id": sandbox_id.as_str() })
            .sort(doc! { "seq": 1 })
            .session(&mut *session)
            .await
            .map_err(EventAppendError::Driver)?;
        let mut sequence = 0_u64;
        while cursor
            .advance(&mut *session)
            .await
            .map_err(EventAppendError::Driver)?
        {
            observe(cursor.current().as_bytes().len());
            let row = decoded(|| cursor.deserialize_current()).map_err(EventAppendError::Driver)?;
            let event = read_event(&row).map_err(EventAppendError::Domain)?;
            sequence = event_history_step(sequence, event.seq, last_seq).ok_or_else(conflict)?;
        }
        if !event_head_reached(sequence, last_seq) {
            return Err(conflict());
        }
        Ok(())
    }

    /// Find one event by its key.
    // formal: core — Return the exact event, none when it is absent, or a conflict. | sandbox_storage::event_rules::confirm_snapshot_event
    pub async fn confirm_sandbox_event(
        &self,
        expected: &SandboxEvent,
    ) -> Result<Option<SandboxEvent>, SandboxStoreError> {
        let found = self
            .sandbox_events()
            .find_one(doc! { "_id": event_id(&expected.sandbox_id, expected.seq) })
            .await
            .map_err(unavailable)?;
        confirmed(found, expected)
    }

    /// Find one event by its key in the caller's snapshot.
    // formal: core — Return the exact event of the snapshot, none when it is absent, or a conflict. | sandbox_storage::event_rules::confirm_snapshot_event
    pub async fn confirm_sandbox_event_in(
        &self,
        expected: &SandboxEvent,
        session: &mut ClientSession,
    ) -> Result<Option<SandboxEvent>, SandboxStoreError> {
        let found = self
            .sandbox_events()
            .find_one(doc! { "_id": event_id(&expected.sandbox_id, expected.seq) })
            .read_concern(ReadConcern::snapshot())
            .session(session)
            .await
            .map_err(unavailable)?;
        confirmed(found, expected)
    }

    /// Settle an append whose commit result is unknown, at the time of that commit.
    // formal: core — Read the event only when the parent head is exactly its sequence. | sandbox_storage::event_reads::rules::event_head_reached
    pub async fn confirm_unknown_event_append(
        &self,
        expected: &SandboxEvent,
        snapshot_time: Timestamp,
        require: RequireEventParent,
    ) -> Result<Option<SandboxEvent>, SandboxStoreError> {
        let parents = self.sandboxes();
        let mut session = parents
            .client()
            .start_session()
            .snapshot(true)
            .snapshot_time(snapshot_time)
            .await
            .map_err(unavailable)?;
        let parent = parents
            .find_one(doc! { "_id": expected.sandbox_id.as_str() })
            .projection(doc! { "document_schema_version": 1, "last_seq": 1 })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let Some(parent) = parent else {
            return Ok(None);
        };
        if !event_head_reached(expected.seq, event_head(&parent, require)?) {
            return Ok(None);
        }
        self.confirm_sandbox_event_in(expected, &mut session).await
    }

    /// Find the rows a page has. None means there is nothing to read.
    // formal: core — Refuse a limit outside the page size, and read no event when the page has no row. | sandbox_storage::event_reads::rules::event_page_limit
    pub async fn sandbox_event_page(
        &self,
        sandbox_id: &SandboxId,
        after: u64,
        limit: u16,
        require: RequireEventParent,
    ) -> Result<Option<SandboxEventPage>, SandboxStoreError> {
        if !event_page_limit(limit, MAX_PAGE_SIZE) {
            return Err(SandboxStoreError::InvalidPage);
        }
        let Some(parent) = self
            .sandboxes()
            .find_one(doc! { "_id": sandbox_id.as_str() })
            .projection(doc! { "document_schema_version": 1, "last_seq": 1 })
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let last_seq = event_head(&parent, require)?;
        if event_page_length(after, last_seq, limit) == 0 {
            return Ok(None);
        }
        Ok(Some(SandboxEventPage {
            after,
            last_seq,
            limit,
            range: (
                signed(after, "sandbox event cursor")
                    .map_err(|_| SandboxStoreError::InvalidPage)?,
                signed(last_seq, "sandbox event high water").map_err(SandboxStoreError::Corrupt)?,
            ),
        }))
    }

    /// Read the rows of a page. `observe` receives the size of every row, also of one that cannot be decoded.
    // formal: core — Return the rows only when they are the whole unbroken page. | sandbox_storage::event_reads::rules::event_page_length
    pub async fn read_sandbox_event_page(
        &self,
        sandbox_id: &SandboxId,
        page: SandboxEventPage,
        mut observe: impl FnMut(usize) + Send,
    ) -> Result<Vec<SandboxEvent>, SandboxStoreError> {
        let (after, high_water) = page.range;
        let mut cursor = self
            .sandbox_events()
            .find(doc! {
                "sandbox_id": sandbox_id.as_str(),
                "seq": { "$gt": after, "$lte": high_water },
            })
            .sort(doc! { "seq": 1 })
            .limit(i64::from(page.limit))
            .await
            .map_err(unavailable)?;
        let mut events = Vec::new();
        while cursor.advance().await.map_err(unavailable)? {
            observe(cursor.current().as_bytes().len());
            let row = decoded(|| cursor.deserialize_current()).map_err(unavailable)?;
            events.push(read_event(&row)?);
        }
        verify_contiguous(page.after, page.last_seq, page.limit, &events)?;
        Ok(events)
    }
}
