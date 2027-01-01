//! CMA collection bindings for the measured custody index.

use super::{CaptureError, Document, TransactionError};
use crate::store::durability::majority_collection;
use crate::store::migrations::measured_index::{MANIFESTS, PROJECTIONS};
pub(super) use cma_usage::measured_index::root_store::store_error;
use cma_usage::measured_index::{
    model,
    root_store::{self, RootStore},
    sharded_capacity, sharded_generation,
};
use mongodb::{ClientSession, Collection, Database};

#[path = "backfill_ports.rs"]
mod backfill_ports;
pub(super) use backfill_ports::TransactionHooks;
#[path = "reader_ports.rs"]
mod reader_ports;
#[path = "writer_ports.rs"]
mod writer_ports;

#[derive(Clone)]
pub(super) struct IndexedCustody {
    database: Database,
    projections: Collection<Document>,
    manifests: Collection<Document>,
    originals: Collection<Document>,
    writer_floor: String,
}

impl IndexedCustody {
    // formal: blocked — MongoDB Database provides the original majority collections after the writer floor goes through the Usage digest rule. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(super) fn new(database: &Database, writer_floor: String) -> Result<Self, CaptureError> {
        if !model::valid_digest(&writer_floor) {
            return Err(CaptureError::Corrupt);
        }
        Ok(Self {
            database: database.clone(),
            projections: majority_collection(database, PROJECTIONS),
            manifests: majority_collection(database, MANIFESTS),
            originals: majority_collection(database, super::COLLECTION),
            writer_floor,
        })
    }

    // formal: no decision — Borrow the existing manifest handle and writer floor.
    fn root_store(&self) -> RootStore<'_> {
        RootStore {
            manifests: &self.manifests,
            writer_floor: &self.writer_floor,
        }
    }

    // formal: blocked — MongoDB ClientSession supplies the original root to the Usage measured_index_ready_generation rule. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn ready_generation(
        &self,
        session: &mut ClientSession,
    ) -> Result<u64, TransactionError> {
        self.root_store().ready_generation(session).await
    }

    // formal: blocked — MongoDB ClientSession supplies the actual retained root to measured_index_legacy_root. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    async fn root(
        &self,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<model::Generation, TransactionError> {
        self.root_store().root(session, snapshot).await
    }
}

// formal: blocked — MongoDB Database provides the original majority collection to the Usage measured_index_root_exists rule. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
pub(super) async fn started(database: &Database) -> Result<bool, CaptureError> {
    root_store::started(&majority_collection::<Document>(database, MANIFESTS)).await
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
