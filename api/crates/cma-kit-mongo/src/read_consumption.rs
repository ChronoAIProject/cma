//! Raw BSON measurement and counters for one find traversal.
use mongodb::{ClientSession, Cursor, SessionCursor};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_consumption_spec.rs");

/// A traversal starts incomplete and retains any rows consumed before its end.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default)]
pub struct ReadConsumption {
    pub documents: u64,
    pub bytes: u64,
    pub completed: bool,
}

/// The increments published for a finished traversal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReadDeltas {
    pub operations: u64,
    pub failures: u64,
    pub documents: u64,
    pub bytes: u64,
}

impl ReadConsumption {
    /// Rule — Count one raw row and its encoded bytes, saturating the two counters independently.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        read_document_rule(*old(self), *final(self), encoded_bytes)
    ))]
    pub fn document(&mut self, encoded_bytes: u64) {
        self.documents = self.documents.saturating_add(1);
        self.bytes = self.bytes.saturating_add(encoded_bytes);
    }

    /// Rule — Mark the traversal successful and preserve its consumed counters.
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        read_complete_rule(*old(self), *final(self))
    ))]
    pub fn complete(&mut self) {
        self.completed = true;
    }

    /// Rule — Publish exactly one operation, a failure when incomplete, and the full consumed counts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_deltas_rule(*self, result)))]
    pub fn deltas(&self) -> ReadDeltas {
        ReadDeltas {
            operations: 1,
            failures: if self.completed { 0 } else { 1 },
            documents: self.documents,
            bytes: self.bytes,
        }
    }
}

/// Advance the cursor and report the encoded size of the current document.
// formal: blocked — Preserve the driver refusal and measure only the raw row returned by a successful advance. | read_consumption::cursor_measurement_preserves_batches_exhaustion_and_session_errors
pub async fn advance_and_measure<T>(
    cursor: &mut Cursor<T>,
) -> mongodb::error::Result<Option<usize>> {
    let advanced = cursor.advance().await?;
    Ok(advanced.then(|| cursor.current().as_bytes().len()))
}

/// Advance in the caller's session and report the encoded size of the current document.
// formal: blocked — Forward the exact session, preserve the driver refusal, and measure only a successful raw row. | read_consumption::cursor_measurement_preserves_batches_exhaustion_and_session_errors
pub async fn advance_session_and_measure<T>(
    cursor: &mut SessionCursor<T>,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<usize>> {
    let advanced = cursor.advance(session).await?;
    Ok(advanced.then(|| cursor.current().as_bytes().len()))
}
