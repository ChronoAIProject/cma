//! Append Sandbox events in the caller's transaction, one unbroken sequence per Sandbox.
use super::event_records::event_document;
use super::records::{signed, unsigned};
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

pub mod rules;
use rules::{
    event_batch, event_sequence, grant_event_admitted, EventBatch, GrantEvent,
};

/// A refused append, or the driver error that decides whether the caller retries.
pub enum EventAppendError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

/// How the caller finds and accepts the versioned Sandbox row of an event.
#[derive(Clone, Copy)]
pub struct EventParentSchema {
    pub query: fn(Document) -> Document,
    pub require: fn(&Document) -> Result<(), String>,
}

// formal: no decision — Keep the existing corrupt-record error of the event stream.
fn corrupt(error: String) -> EventAppendError {
    EventAppendError::Domain(SandboxStoreError::Corrupt(error))
}

// formal: blocked — Map a duplicate-only MongoDB failure to a taken sequence. | MongoDB driver error | cma_kit_mongo::transactions::is_duplicate_key applies duplicate_key to the original error; this call keeps the driver error on refusal. | mixed_append_errors_preserve_the_original_driver_reply
fn append_error(error: mongodb::error::Error) -> EventAppendError {
    if is_duplicate_key(&error) {
        EventAppendError::Domain(SandboxStoreError::SequenceConflict)
    } else {
        EventAppendError::Driver(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{append_error, EventAppendError};
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::{
        bson::{self, doc},
        error::{Error, ErrorKind},
    };

    #[test]
    fn mixed_append_errors_preserve_the_original_driver_reply() {
        let batch = |second_code| {
            let insert_many = bson::deserialize_from_document(doc! {
                "writeErrors": [
                    {"index": 0_i32, "code": 11_000_i32, "errmsg": "duplicate"},
                    {"index": 1_i32, "code": second_code, "errmsg": "other write"},
                ],
            })
            .unwrap();
            Error::from(ErrorKind::InsertMany(insert_many))
        };
        assert!(matches!(
            append_error(batch(11_000)),
            EventAppendError::Domain(SandboxStoreError::SequenceConflict)
        ));
        let mixed = batch(121);
        let original = mixed.to_string();
        let EventAppendError::Driver(driver) = append_error(mixed) else {
            panic!("mixed write batch was treated as a taken sequence")
        };
        assert_eq!(driver.to_string(), original);
    }
}

impl CoreStore {
    /// Write the events that follow an updated Sandbox row, from the sequence the update took.
    // formal: core — Refuse an empty batch, and give every event the next unbroken sequence. | sandbox_storage::event_append::rules::event_sequence
    pub async fn append_sandbox_events_after_update(
        &self,
        session: &mut ClientSession,
        aggregate: &Document,
        sandbox_id: &SandboxId,
        first_seq: u64,
        appended_at: &str,
        kinds: Vec<SandboxEventKind>,
        schema: EventParentSchema,
    ) -> Result<Vec<SandboxEvent>, EventAppendError> {
        let batch = event_batch(kinds.len());
        if batch == EventBatch::Empty {
            return Err(EventAppendError::Domain(
                SandboxStoreError::SequenceConflict,
            ));
        }
        (schema.require)(aggregate).map_err(corrupt)?;
        let mut events = Vec::with_capacity(kinds.len());
        let mut documents = Vec::with_capacity(kinds.len());
        for (offset, kind) in kinds.into_iter().enumerate() {
            let event = SandboxEvent {
                sandbox_id: sandbox_id.clone(),
                seq: event_sequence(first_seq, offset as u64).ok_or(EventAppendError::Domain(
                    SandboxStoreError::SequenceConflict,
                ))?,
                appended_at: appended_at.to_owned(),
                kind,
            };
            documents.push(event_document(&event).map_err(EventAppendError::Domain)?);
            events.push(event);
        }
        if batch == EventBatch::One {
            self.sandbox_events()
                .insert_one(documents.pop().expect("single sandbox event"))
                .session(&mut *session)
                .await
                .map_err(append_error)?;
        } else {
            self.sandbox_events()
                .insert_many(documents)
                .ordered(true)
                .session(&mut *session)
                .await
                .map_err(append_error)?;
        }
        Ok(events)
    }

    /// Append a service access revision. The caller reads its scoped usage from the returned row.
    // formal: core — Refuse every other event kind before the first read or write. | sandbox_storage::event_append::rules::grant_event_admitted
    pub async fn append_sandbox_access_grant_event(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        appended_at: String,
        kind: SandboxEventKind,
        schema: EventParentSchema,
    ) -> Result<(SandboxEvent, Document), EventAppendError> {
        grant_event_admitted(match &kind {
            SandboxEventKind::ServiceAccessRevised { scope } => GrantEvent::AccessRevised(scope),
            other => GrantEvent::Other(other),
        })
        .map_err(|_| EventAppendError::Domain(SandboxStoreError::Conflict))?;
        self.append_sandbox_event_row(session, sandbox_id, appended_at, kind, None, schema)
            .await
    }

    /// Take the next sequence of the Sandbox row and write one event with it.
    /// The row returned is the one read before the sequence advanced.
    // formal: core — Advance the exact sequence that was read, and write the event with its successor. | sandbox_storage::event_append::rules::event_sequence
    pub async fn append_sandbox_event_row(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        appended_at: String,
        kind: SandboxEventKind,
        receipt: Option<Document>,
        schema: EventParentSchema,
    ) -> Result<(SandboxEvent, Document), EventAppendError> {
        let sequence_conflict = || EventAppendError::Domain(SandboxStoreError::SequenceConflict);
        let aggregate = self
            .sandboxes()
            .find_one((schema.query)(doc! {
                "_id": sandbox_id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            }))
            .session(&mut *session)
            .await
            .map_err(EventAppendError::Driver)?
            .ok_or(EventAppendError::Domain(SandboxStoreError::NotFound))?;
        (schema.require)(&aggregate).map_err(corrupt)?;
        let previous = aggregate
            .get_i64("last_seq")
            .map_err(|error| corrupt(error.to_string()))
            .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(corrupt))?;
        let seq = event_sequence(previous, 1).ok_or_else(sequence_conflict)?;
        let advanced = self
            .sandboxes()
            .update_one(
                (schema.query)(doc! {
                    "_id": sandbox_id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "last_seq": signed(previous, "sandbox event sequence").map_err(corrupt)?,
                }),
                doc! { "$set": {
                    "last_seq": signed(seq, "sandbox event sequence").map_err(corrupt)?,
                } },
            )
            .session(&mut *session)
            .await
            .map_err(EventAppendError::Driver)?;
        if !exactly_one_match(advanced.matched_count) {
            return Err(sequence_conflict());
        }
        let event = SandboxEvent {
            sandbox_id: sandbox_id.clone(),
            seq,
            appended_at,
            kind,
        };
        let mut document = event_document(&event).map_err(EventAppendError::Domain)?;
        if let Some(receipt) = receipt {
            document.insert("retained_reopen_receipt", receipt);
        }
        self.sandbox_events()
            .insert_one(document)
            .session(&mut *session)
            .await
            .map_err(append_error)?;
        Ok((event, aggregate))
    }
}
