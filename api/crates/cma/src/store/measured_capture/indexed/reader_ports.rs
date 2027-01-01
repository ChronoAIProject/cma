//! CMA bindings for the measured custody reader.

use super::{CaptureError, Document, IndexedCustody, TransactionError};
use crate::store::measured_capture::{decode, sample_id};
use cma_usage::measured_index::{
    preview::Positions,
    reader::IndexedReader,
};
use layer2_core::sandbox_metrics::measured_evidence::batch::EvidenceScope;
use mongodb::ClientSession;

impl IndexedCustody {
    // formal: no decision — Bind the original snapshot inputs and physical sample key builder.
    pub(in crate::store::measured_capture) fn index_reader(&self) -> IndexedReader<'_> {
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
}
