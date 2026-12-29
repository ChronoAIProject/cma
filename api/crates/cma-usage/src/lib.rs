//! Resource usage, admission accounting and bounded Agent Manager reporting.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[path = "sandbox_usage_evidence/allocated.rs"]
mod allocated_evidence;
mod capacity_request;
mod completeness_uuid;
mod range;
mod report_validation;
mod rules;
mod usage_amount;

#[cfg(verus_keep_ghost)]
pub use allocated_evidence::{project_interval, MinuteFact, Projection};
#[cfg(verus_keep_ghost)]
pub use capacity_request::RequestedCapacity;
#[cfg(verus_keep_ghost)]
pub use completeness_uuid::canonical_v4_uuid;
#[cfg(verus_keep_ghost)]
pub use range::Range;
#[cfg(verus_keep_ghost)]
pub use report_validation::*;
#[cfg(verus_keep_ghost)]
pub use rules::*;
#[cfg(verus_keep_ghost)]
pub use usage_amount::{
    observed_allocation, usage_within, Allocation, HomeObservation, UsageError, UsageTotals,
};

pub mod admission;
pub mod billing_authority;
pub mod budget;
pub mod capacity_bounds;
#[cfg(not(verus_keep_ghost))]
pub mod completeness_contract;
pub mod deployment_capacity;
pub mod limits;
#[cfg(not(verus_keep_ghost))]
pub mod sandbox_metrics;
#[cfg(not(verus_keep_ghost))]
pub mod sandbox_usage;
#[cfg(not(verus_keep_ghost))]
pub mod sandbox_usage_evidence;

use cma_types::clock::seconds_from_rfc3339;
#[cfg(not(verus_keep_ghost))]
use cma_types::{AgentId, CoreError, SandboxId, SubjectId};

#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
mod store {
    pub mod allocation_buckets;
    pub mod mongo;
    pub mod transaction_scope;
    pub(super) mod usage_reports;
}

#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub use store::usage_reports::{
    build_chart_totals, build_owner_chart_projections, build_ranked_projections, chart_documents,
    control_fence, decode, encode, expires, now, optional_query_error, read_chart_projection,
    read_owner_page, read_row, read_row_page, read_series, report_membership_pipeline, unavailable,
    validate_owner_page, Admission, AdmissionBudget, AdmissionRequest, ProjectionBatch,
    ProjectionManifest, TotalProjection, CONTROL, JOBS,
};

#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub mod metric_bindings;
#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub mod metric_rollups;
#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub mod pool;
#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub mod usage_rollups;

#[cfg(all(not(verus_keep_ghost), feature = "reporting"))]
pub use store::{allocation_buckets, mongo::ReportingStore, transaction_scope};

#[cfg(all(not(verus_keep_ghost), feature = "test-support"))]
pub use store::usage_reports::read_reference_series;

#[cfg(all(not(verus_keep_ghost), feature = "test-support"))]
pub use store::usage_reports::benchmark_ranked_projections;
