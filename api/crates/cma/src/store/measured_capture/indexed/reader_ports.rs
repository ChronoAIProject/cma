//! CMA bindings for the measured custody reader.

use super::{model, sharded_generation, CaptureError, Document, IndexedCustody, TransactionError};
use crate::store::measured_capture::{decode, sample_id};
use cma_usage::measured_index::{
    preview::Positions,
    reader::IndexedReader,
    sharded_reader::{Hours, Roots},
};
use layer2_core::sandbox_metrics::measured_evidence::batch::EvidenceScope;
use mongodb::ClientSession;
use std::collections::BTreeMap;

impl IndexedCustody {
    // formal: no decision — Bind the original snapshot inputs and physical sample key builder.
    pub(super) fn index_reader(&self) -> IndexedReader<'_> {
        IndexedReader {
            roots: self.root_store(),
            projections: &self.projections,
            originals: &self.originals,
            decode,
            sample_id,
        }
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_same_bucket. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn verify_reconciled(
        &self,
        original: &Document,
        session: &mut ClientSession,
    ) -> Result<(), CaptureError> {
        self.index_reader().verify_reconciled(original, session).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_support_window. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn read_scope(
        &self,
        scope: &EvidenceScope,
        cutoff_ms: u64,
        session: &mut ClientSession,
    ) -> Result<Positions, CaptureError> {
        self.index_reader().read_scope(scope, cutoff_ms, session).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_read_span. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(in crate::store::measured_capture) async fn read_anchor(
        &self,
        anchor: &str,
        from: u64,
        to: u64,
        session: &mut ClientSession,
    ) -> Result<Positions, CaptureError> {
        self.index_reader().read_anchor(anchor, from, to, session).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_manifest_read. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(super) async fn read_hour(
        &self,
        root: &model::Generation,
        hour: u64,
        session: &mut ClientSession,
    ) -> Result<model::HourDirectory, TransactionError> {
        self.index_reader().read_hour(root, hour, session).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_same_bucket. | indexed_custody_matches_exhaustive_and_refuses_missing_projection_before_freeze
    pub(super) async fn read_bucket(
        &self,
        root: &model::Generation,
        hour: u64,
        series: &str,
        directory: &model::HourDirectory,
        session: &mut ClientSession,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(model::Projection, Document)>, TransactionError> {
        self.index_reader().read_bucket(root, hour, series, directory, session, budget).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_shard_identity. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    pub(super) async fn read_shard_roots(
        &self,
        root: &sharded_generation::ShardedGeneration,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<Roots, TransactionError> {
        self.index_reader().read_shard_roots(root, session, metadata).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_hour_belongs. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    pub(super) async fn read_shard_days(
        &self,
        generation: u64,
        roots: &Roots,
        day: u64,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<BTreeMap<u8, model::DayDirectory>, TransactionError> {
        self.index_reader().read_shard_days(generation, roots, day, session, metadata).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_count_read. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    pub(super) async fn read_shard_hour_documents(
        &self,
        generation: u64,
        hour: u64,
        days: &BTreeMap<u8, model::DayDirectory>,
        session: &mut ClientSession,
        metadata: &mut usize,
    ) -> Result<Hours, TransactionError> {
        self.index_reader().read_shard_hour_documents(generation, hour, days, session, metadata).await
    }

    // formal: blocked — MongoDB ClientSession supplies the existing snapshot and original read inputs to measured_index_permit_usage. | sharded_index_handoff_reconciles_previous_custody_and_refuses_missing_membership
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn read_shard_bucket(
        &self,
        generation: u64,
        hour: u64,
        series: &str,
        directories: &Hours,
        session: &mut ClientSession,
        metadata: &mut usize,
        budget: &mut (usize, usize),
    ) -> Result<Vec<(model::Projection, Document)>, TransactionError> {
        self.index_reader().read_shard_bucket(
            generation, hour, series, directories, session, metadata, budget,
        ).await
    }
}
