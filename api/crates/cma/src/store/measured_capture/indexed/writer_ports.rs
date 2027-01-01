//! CMA bindings for the measured custody writer.

use super::{Document, IndexedCustody, TransactionError};
use cma_usage::measured_index::writer::IndexedWriter;
use mongodb::ClientSession;

impl IndexedCustody {
    // formal: no decision — Borrow the original reader's collections, decoder and root store for writes.
    pub(super) fn index_writer(&self) -> IndexedWriter<'_> {
        IndexedWriter { reader: self.index_reader() }
    }

    // formal: blocked — MongoDB ClientSession keeps the original projection write in the same transaction through measured_index_ready_generation. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn append(
        &self,
        source: &Document,
        inserted: bool,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        self.index_writer().append(source, inserted, session).await
    }
}
