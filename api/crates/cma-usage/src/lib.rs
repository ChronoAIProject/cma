//! Resource usage, admission accounting and bounded Agent Manager reporting.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod allocated_evidence;
mod capacity_request;
mod completeness_uuid;
mod range;
mod report_validation;
mod rules;
mod usage_amount;
mod usage_event_wire;

#[cfg(verus_keep_ghost)]
include!("exports_spec.rs");

pub mod admission;
#[cfg(feature = "reporting")]
pub mod allocation_deadline;
pub mod billing_authority;
pub mod billing_payload;
pub mod budget;
pub mod capacity_bounds;
pub mod completeness_contract;
pub mod deployment_capacity;
pub mod limits;
pub mod report_admission_rules;
pub use report_admission_rules::AdmissionBudget;
pub mod report_authority_rules;
#[allow(dead_code)]
mod report_chunk_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::chunk as report_chunk;
#[allow(dead_code)]
mod report_finish_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::finish as report_finish;
pub mod report_options_rules;
#[allow(dead_code)]
mod report_owner_allocation_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::owner_allocation as report_owner_allocation;
#[allow(dead_code)]
mod report_retirement_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::retirement as report_retirement;
#[allow(dead_code)]
mod report_row_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::row_write as report_row;
pub mod report_snapshot;
#[allow(dead_code)]
mod report_view_admission_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::view_admission as report_view_admission;
#[allow(dead_code)]
mod report_work_lease_rules;
#[cfg(feature = "reporting")]
pub use store::usage_reports::work_lease as report_work_lease;
#[cfg(feature = "reporting")]
pub mod report_trace;
pub mod sandbox_metrics;
pub mod sandbox_usage;
pub mod sandbox_usage_evidence;
pub mod usage_export;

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
    control_fence, decode, encode, expires, now, optional_query_error,
    options as report_options_storage, read_chart_projection, read_owner_page, read_row,
    read_row_page, read_series, report_membership_pipeline, snapshot as report_snapshot_storage,
    unavailable, validate_owner_page, Admission, AdmissionRequest, ProjectionBatch,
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
