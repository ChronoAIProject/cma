//! CMA bindings for the measured custody writer.

use super::{model, sharded_generation, Document, IndexedCustody, TransactionError};
use cma_usage::measured_index::writer::IndexedWriter;
use mongodb::ClientSession;

impl IndexedCustody {
    // formal: no decision — Borrow the original reader's collections, decoder and root store for writes.
    fn index_writer(&self) -> IndexedWriter<'_> {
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

    // formal: blocked — MongoDB ClientSession keeps the original projection write in the same transaction through measured_index_write_increment. | indexed_capture_retries_from_a_fresh_snapshot_after_manifest_conflict
    pub(super) async fn publish_root(
        &self,
        root: &mut model::Generation,
        previous: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        self.index_writer().publish_root(root, previous, session).await
    }

    // formal: blocked — MongoDB ClientSession keeps the original projection write in the same transaction through measured_index_write_increment. | concurrent_indexed_captures_converge_under_generation_root_contention
    pub(super) async fn insert_projection(
        &self,
        root: &mut model::Generation,
        projection: &model::Projection,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        self.index_writer().insert_projection(root, projection, session).await
    }

    // formal: blocked — MongoDB ClientSession keeps the original projection write in the same transaction through measured_index_shard_write. | sharded_index_captures_one_hot_physical_series_through_independent_replicas
    pub(super) async fn append_sharded_row(
        &self,
        root: &sharded_generation::ShardedGeneration,
        source: &Document,
        inserted: bool,
        session: &mut ClientSession,
    ) -> Result<(), TransactionError> {
        self.index_writer().append_sharded_row(root, source, inserted, session).await
    }
}
