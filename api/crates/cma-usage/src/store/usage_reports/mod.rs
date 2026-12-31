mod admission;
mod allocation_deadline;
pub use allocation_deadline::{allocation_operation, ALLOCATION_DB_DEADLINE, REPORTING_HOLD_DEADLINE};
pub use admission::{Admission, AdmissionBudget, AdmissionRequest, CONTROL, JOBS};
mod chart_encoding;
mod chart_projections;
mod charts;
mod control;
mod controlled_updates;
mod initial_snapshot;
mod projection_authority;
pub mod snapshot;
pub mod view_admission;
mod view_finish;
pub use view_finish::ViewFinishRequest;
mod view_authority;

mod diagnostic_store_plan;
mod diagnostics;
#[cfg(test)]
mod diagnostic_projection_tests;
#[cfg(test)]
mod diagnostic_rule_tests;
mod option_reader;
pub mod options;
pub mod owner_allocation;
mod owners;
mod owner_names;
pub use owner_names::hydrate_report_owner_names;
mod projection_codec;
mod projection_manifest;
pub use projection_manifest::ProjectionManifest;
mod progress;
mod projection_reads;
mod ranked_buckets;
mod receipt;
pub use receipt::{ReceiptLiveOwner, ReceiptSources, ALLOCATION_STATES};
mod reports;
pub mod retirement;
mod rows;
mod submission;
pub use submission::ReportNotifications;
mod total_projection;

pub use chart_projections::{
    build_chart_totals, build_owner_chart_projections, build_ranked_projections, ProjectionBatch,
};
pub use charts::{chart_documents, read_series};
pub use control::fence as control_fence;
pub use owners::{read_owner_page, validate_owner_page};
pub use progress::Progress;
pub use projection_reads::read_chart_projection;
pub use reports::report_membership_pipeline;
pub use rows::{read_row, read_row_page};
pub use total_projection::TotalProjection;

pub const ROWS: &str = "sandbox_usage_report_rows";
pub const CHARTS: &str = "sandbox_usage_report_charts";
pub const GENERATION_FIELD: &str = "projection_generation";
pub const MANIFEST_FIELD: &str = "projection_manifest";
pub const INVALIDATED_FIELD: &str = "projection_invalidated";

use crate::sandbox_metrics::{MetricsError, Result};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn unavailable(error: impl std::fmt::Display) -> MetricsError {
    tracing::warn!(target: "cma::store::usage_reports", error=%error,"reporting store unavailable");
    MetricsError::Unavailable
}
/// Optional read work may be omitted after a definite server query timeout.
/// Keep all other driver failures distinct from an exhausted work budget.
pub fn optional_query_error(error: mongodb::error::Error) -> MetricsError {
    if matches!(error.kind.as_ref(), mongodb::error::ErrorKind::Command(command) if command.code == 50)
    {
        MetricsError::Busy
    } else {
        MetricsError::Unavailable
    }
}
pub fn encode<T: Serialize>(record: &T) -> Result<mongodb::bson::Bson> {
    mongodb::bson::serialize_to_bson(record).map_err(unavailable)
}
pub fn decode<T: DeserializeOwned>(document: &Document) -> Result<T> {
    if document.get_i64("document_schema_version").ok() != Some(1) {
        return Err(MetricsError::Unavailable);
    }
    mongodb::bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or(MetricsError::Unavailable)?,
    )
    .map_err(unavailable)
}
pub fn expires(at: u64) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis((at * 1000) as i64)
}

#[cfg(feature = "test-support")]
pub use charts::read_reference_series;

#[cfg(feature = "test-support")]
pub use chart_projections::benchmark_ranked_projections;
