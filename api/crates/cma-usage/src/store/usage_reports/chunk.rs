//! Budget and counter writes for preencoded reporting rows and charts.

use crate::{
    report_chunk_rules::{report_chunk_add, report_chunk_plan},
    sandbox_metrics::{MetricsError, Result},
};
use mongodb::bson::{doc, Document, RawDocumentBuf};

use super::retirement::GENERATION_FIELD;

pub use crate::report_chunk_rules::{ChunkChildren, ReportChunkPlan};

// formal: core — Raw BSON supplies lengths to report_chunk_add and exact row and chart counts to report_chunk_plan. | report_chunk::report_chunk_preserves_fence_and_order
pub fn prepare_chunk(
    rows: &[RawDocumentBuf],
    charts: &[RawDocumentBuf],
    cap: i64,
) -> Result<ReportChunkPlan> {
    let bytes = rows.iter().chain(charts).try_fold(0, |total, document| {
        report_chunk_add(total, document.as_bytes().len() as i64).ok_or(MetricsError::Busy)
    })?;
    report_chunk_plan(bytes, cap, rows.len(), charts.len()).ok_or(MetricsError::Busy)
}

// formal: core — BSON encodes the exact report_chunk_plan budget and deltas. The lease expression remains a separate conjunct. | report_chunk::report_chunk_preserves_fence_and_order
pub fn chunk_write(lease: Document, plan: &ReportChunkPlan) -> (Document, Document) {
    let fence = doc! {"$and":[lease, {
        GENERATION_FIELD:{"$exists":false},
        "bytes":{"$lte":plan.remaining_bytes},
        "$expr":{"$lte":[{"$add":["$bytes",plan.bytes]},"$reserved_bytes"]},
    }]};
    let update = doc! {"$inc":{"bytes":plan.bytes,"row_count":plan.rows,"chart_count":plan.charts}};
    (fence, update)
}
