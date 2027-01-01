//! CMA collection bindings for the measured custody index.

use super::{CaptureError, Document, TransactionError};
use crate::store::durability::majority_collection;
use crate::store::migrations::measured_index::{MANIFESTS, PROJECTIONS};
pub(super) use cma_usage::measured_index::root_store::store_error;
use cma_usage::measured_index::{
    model,
    root_store::{self, ActiveGeneration, RootStore},
    sharded_capacity, sharded_generation,
};
use mongodb::{ClientSession, Collection, Database};
use serde::{de::DeserializeOwned, Serialize};

#[path = "backfill.rs"]
mod backfill;
#[path = "reader.rs"]
mod reader;
#[path = "sharded_backfill.rs"]
mod sharded_backfill;
#[path = "sharded_certify.rs"]
mod sharded_certify;
#[path = "sharded_reader.rs"]
mod sharded_reader;
#[path = "sharded_writer.rs"]
mod sharded_writer;
#[path = "writer.rs"]
mod writer;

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

    // formal: blocked — MongoDB ClientSession and snapshot read concern supply the actual BSON to measured_index_select_generation. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    async fn active_generation(
        &self,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<ActiveGeneration, TransactionError> {
        self.root_store().active_generation(session, snapshot).await
    }

    // formal: blocked — MongoDB ClientSession supplies the actual manifest row and original expected digest to measured_index_manifest_read. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    async fn manifest<T: Serialize + DeserializeOwned + Default>(
        &self,
        id: &str,
        generation: u64,
        expected: Option<&str>,
        snapshot: bool,
        session: &mut ClientSession,
    ) -> Result<T, TransactionError> {
        self.root_store()
            .manifest(id, generation, expected, snapshot, session)
            .await
    }

    // formal: blocked — MongoDB ClientSession supplies the legacy manifest write to the Usage projection_matched rule. | indexed_capture_retries_from_a_fresh_snapshot_after_manifest_conflict
    async fn replace_manifest<T: Serialize>(
        &self,
        id: &str,
        generation: u64,
        previous: Option<&str>,
        value: &T,
        session: &mut ClientSession,
    ) -> Result<String, TransactionError> {
        self.root_store()
            .replace_manifest(id, generation, previous, value, session)
            .await
    }

    // formal: blocked — MongoDB ClientSession supplies the versioned manifest write to the Usage projection_matched rule. | indexed_capture_retries_from_a_fresh_snapshot_after_manifest_conflict
    async fn write_manifest<T: Serialize>(
        &self,
        id: &str,
        generation: u64,
        version: i64,
        previous: Option<&str>,
        value: &T,
        session: &mut ClientSession,
    ) -> Result<String, TransactionError> {
        self.root_store()
            .write_manifest(id, generation, version, previous, value, session)
            .await
    }
}

// formal: blocked — MongoDB Database provides the original majority collection to the Usage measured_index_root_exists rule. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
pub(super) async fn started(database: &Database) -> Result<bool, CaptureError> {
    root_store::started(&majority_collection::<Document>(database, MANIFESTS)).await
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
