//! Resource usage, admission accounting and bounded Agent Manager reporting.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod allocated_evidence;
mod allocation_deadline_rule;
mod capacity_request;
mod completeness_uuid;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod projection_batch_rules;
mod range;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod report_progress_rules;
mod report_validation;
mod rules;
mod usage_amount;
mod usage_event_wire;

#[cfg(verus_keep_ghost)]
include!("exports_spec.rs");

pub mod admission;
pub mod billing_authority;
pub mod budget;
pub mod capacity_bounds;
pub mod checkpoint_sweep;
pub mod completeness_contract;
pub mod completeness_delivery;
pub mod completeness_prefix;
#[path = "completeness/completeness_outcome_plan.rs"]
pub mod completeness_outcomes;
pub mod credit_standing;
pub mod credit_active_sweep;
pub mod deployment_capacity;
pub mod delivery_sweep;
#[path = "store/model_budget/inventory_budget.rs"]
pub mod inventory_budget;
#[path = "store/model_budget/inventory_linkage.rs"]
pub mod inventory_linkage;
pub mod limits;
pub mod opening_replay;
pub mod opening_delivery;
#[cfg(any(feature = "reporting", feature = "nyxid-standing"))]
pub mod nyxid_object;
pub mod receipt_authority;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod receipt_query_plan;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod receipt_window;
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
    pub(super) mod measured_receipt;
    pub mod transaction_scope;
    pub(super) mod usage_reports;
}

#[cfg(feature = "reporting")]
pub use store::usage_reports::{
    allocation_operation, ALLOCATION_DB_DEADLINE, REPORTING_HOLD_DEADLINE,
    build_chart_totals, build_owner_chart_projections, build_ranked_projections, chart_documents,
    control_fence, decode, encode, expires, now, optional_query_error, read_chart_projection,
    read_owner_page, read_row, read_row_page, read_series, report_membership_pipeline, unavailable,
    validate_owner_page, Admission, AdmissionBudget, AdmissionRequest, ProjectionBatch,
    ProjectionManifest, Progress, ReceiptLiveOwner, ReceiptSources, TotalProjection,
    ALLOCATION_STATES, CONTROL, JOBS,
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

#[cfg(feature = "reporting")]
pub use store::measured_receipt::{measured_receipt_at, MeasuredReceiptHistory};
