//! Resource usage, admission accounting and bounded Agent Manager reporting.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod allocated_evidence;

#[allow(dead_code, reason = "used by reporting storage")]
mod allocation_bucket_coverage;
#[allow(dead_code, reason = "used by reporting storage")]
mod allocation_bucket_publication;
mod capacity_request;
mod completeness_uuid;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod projection_batch_rules;
mod range;
mod report_validation;
#[allow(dead_code, reason = "used by reporting storage")]
mod rollup_rules;
mod rules;
mod usage_amount;
mod usage_event_wire;

#[cfg(verus_keep_ghost)]
include!("exports_spec.rs");

pub mod admission;
pub mod billing_authority;
pub mod budget;
pub mod capacity_bounds;
pub mod completeness_contract;
pub mod completeness_delivery;
pub mod completeness_prefix;
pub mod deployment_capacity;
pub mod limits;
pub mod sandbox_metrics;
pub mod sandbox_usage;
pub mod sandbox_usage_evidence;

use cma_types::clock::seconds_from_rfc3339;
#[cfg(test)]
use cma_types::{SandboxId, SubjectId};

#[cfg(feature = "reporting")]
mod store {
    pub mod allocation_buckets;
    pub mod mongo;
    pub mod transaction_scope;
    pub(super) mod usage_reports;
}

#[cfg(feature = "reporting")]
pub use store::usage_reports::{
    build_chart_totals, build_owner_chart_projections, build_ranked_projections, chart_documents,
    control_fence, decode, encode, expires, now, optional_query_error, read_chart_projection,
    read_owner_page, read_row, read_row_page, read_series, report_membership_pipeline, unavailable,
    validate_owner_page, Admission, AdmissionBudget, AdmissionRequest, ProjectionBatch,
    ProjectionManifest, TotalProjection, CONTROL, JOBS,
};

#[cfg(feature = "reporting")]
pub mod metric_bindings;
#[cfg(feature = "reporting")]
pub mod metric_rollups;
#[cfg(feature = "reporting")]
pub mod pool;
#[cfg(feature = "reporting")]
pub mod usage_rollups;

#[cfg(feature = "reporting")]
pub use store::{allocation_buckets, mongo::ReportingStore, transaction_scope};

#[cfg(feature = "test-support")]
pub use store::usage_reports::read_reference_series;

#[cfg(feature = "test-support")]
pub use store::usage_reports::benchmark_ranked_projections;
