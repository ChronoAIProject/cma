//! CMA collection and indexed-read bindings for the measured preview.

use super::{decode, CaptureError, Document, MeasuredCapture};
use cma_usage::measured_index::preview::{self, Positions, PreviewStore};
pub(super) use cma_usage::measured_index::preview::{custody_samples, Position, MAX_ROWS};
use layer2_core::sandbox_metrics::Range;
#[cfg(test)]
use mongodb::bson::doc;
use mongodb::ClientSession;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

impl MeasuredCapture {
    // formal: no decision — Borrow the original client, collection and observation decoder.
    fn preview_store(&self) -> PreviewStore<'_> {
        PreviewStore {
            client: &self.client,
            rows: &self.rows,
            decode,
        }
    }

    // formal: blocked — MongoDB snapshot reads back the requested window and the actual row cap through measured_preview_window. | measured_preview_preserves_disputed_positions_and_refuses_incomplete_scans
    pub(super) async fn preview(&self, anchor: &str, window: Range) -> Result<Value, CaptureError> {
        self.preview_bounded(anchor, window, MAX_ROWS).await
    }

    // formal: blocked — MongoDB ClientSession supplies the original indexed or exhaustive snapshot read to measured_preview_window. | measured_preview_keeps_one_snapshot_across_concurrent_dispute_and_get_more
    async fn preview_bounded(
        &self,
        anchor: &str,
        window: Range,
        row_limit: usize,
    ) -> Result<Value, CaptureError> {
        let indexed = self.indexed.as_ref().map(|indexed| {
            async move |anchor: &str, from, to, session: &mut ClientSession| {
                indexed.read_anchor(anchor, from, to, session).await
            }
        });
        self.preview_store()
            .preview_bounded(anchor, window, row_limit, indexed)
            .await
    }

    // formal: blocked — MongoDB ClientSession supplies the snapshot cursor and original limit to measured_preview_scan. | measured_preview_keeps_one_snapshot_across_concurrent_dispute_and_get_more
    pub(super) async fn read_positions(
        &self,
        session: &mut ClientSession,
        row_limit: usize,
    ) -> Result<Positions, CaptureError> {
        self.preview_store()
            .read_positions(session, row_limit)
            .await
    }
}

// formal: blocked — MongoDB BSON Document and the original observation decoder carry actual evidence to measured_preview_retain. | measured_preview_preserves_disputed_positions_and_refuses_incomplete_scans
pub(super) fn retain(positions: &mut Positions, row: &Document) -> Result<(), CaptureError> {
    preview::retain(positions, row, decode)
}

#[cfg(test)]
#[path = "preview/tests.rs"]
mod tests;
