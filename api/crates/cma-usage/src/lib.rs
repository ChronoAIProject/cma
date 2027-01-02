//! Resource usage, admission accounting and bounded Agent Manager reporting.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod allocated_capture_rules;
pub mod allocated_delivery_rules;
mod allocated_evidence;
pub mod allocated_inventory_rules;
pub mod allocated_payload_rules;
pub mod allocated_project_rules;
pub mod allocated_producer_rules;
pub mod allocated_projection_rules;
pub mod allocated_stream_rules;
pub mod allocated_transport_rules;
pub mod nyxid_cursor_page_rules;
pub mod raw_allocation_rules;
pub mod allocation_read_rules;
pub mod allocation_bucket_read_rules;
pub mod allocation_bucket_schema_plan;
pub mod allocation_bucket_lease_rules;
pub mod allocation_bucket_worker_rules;
pub mod allocation_maintenance_rules;
pub mod on_demand_view_rules;
pub mod report_warmer_rules;
pub mod report_schema_rules;
pub mod report_lifecycle_rules;
pub mod report_work_rules;
pub mod report_inventory_rules;
pub mod report_projection_writer_rules;
pub mod report_read_rules;
pub mod report_pressure_rules;
pub mod report_store_startup_rules;
#[cfg(feature = "reporting")]
pub mod usage_store_rules;
#[cfg(feature = "reporting")]
pub mod usage_lifecycle_fold;
#[cfg(feature = "reporting")]
pub mod usage_save_custody_rules;
pub mod report_trace_rules;
#[allow(dead_code, reason = "used by reporting storage")]
mod allocation_bucket_publication;
#[allow(dead_code, reason = "used by reporting storage")]
mod allocation_bucket_coverage;
pub mod allocation_rollup_rules;
mod owner_labels;
mod allocation_deadline_rule;
mod capacity_request;
mod completeness_uuid;
#[allow(dead_code, reason = "used by reporting storage")]
mod diagnostic_bindings_rules;
#[allow(dead_code, reason = "used by reporting storage")]
mod diagnostic_freshness;
#[allow(dead_code, reason = "used by reporting storage")]
mod diagnostic_identity;
#[allow(dead_code, reason = "used by reporting storage")]
mod diagnostic_keys;
mod measured_payload_rules;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod measured_record_rules;
mod measured_delivery_plan;
mod measured_discovery_plan;
mod measured_lease_rules;
mod measured_bridge_plan;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod projection_batch_rules;
mod range;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod report_progress_rules;
pub mod report_submission_rules;
mod report_validation;
mod rules;
mod usage_amount;
pub mod usage_delivery_reconciliation;
mod usage_event_wire;
mod usage_export_cursor_v1;
pub mod usage_outbox_rules;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod usage_export_key_rules;

pub use usage_export_cursor_v1::StoredCursorV1;

#[cfg(verus_keep_ghost)]
include!("exports_spec.rs");

pub mod admission;
pub mod admission_count_rules;
pub mod admission_counts;
pub mod admission_history_rules;
pub mod admission_history_shape;
pub mod billing_authority;
mod billing_format;
pub mod budget;
pub mod budget_baseline_rules;
pub mod budget_cancellation_rules;
pub mod budget_counter_rules;
pub mod budget_counter_accounting_rules;
pub mod budget_period_storage_rules;
pub mod budget_stop_authority_rules;
pub mod budget_stop_source_rules;
pub mod budget_spend_ledger_rules;
pub mod budget_request_rules;
pub mod budget_evaluation_rules;
pub mod budget_transition_rules;
pub mod capacity_bounds;
pub mod checkpoint_sweep;
pub mod completeness_contract;
pub mod completeness_delivery;
pub mod completeness_prefix;
#[path = "completeness/completeness_outcome_plan.rs"]
pub mod completeness_outcomes;
pub mod credit_standing;
pub mod credit_active_sweep;
pub mod cold_allocation_clock;
pub mod cold_allocation_rules;
#[cfg(feature = "reporting")]
pub mod cold_allocation_telemetry;
pub mod completeness_backfill_rules;
pub mod completeness_delivery_rules;
#[cfg(feature = "reporting")]
pub mod completeness_delivery_storage;
pub mod completeness_publication_rules;
pub mod measured_completeness_rules;
pub mod measured_freeze_rules;
pub mod measured_prepare_rules;
pub mod measured_publication_rules;
pub mod measured_repair_cli_rules;
pub mod measured_repair_rules;
pub mod measured_replay_rules;
pub mod measured_index_capacity_rules;
pub mod measured_index_generation_rules;
pub mod measured_index_model_rules;
pub mod measured_index_root_rules;
pub mod measured_index_reader_rules;
pub mod measured_index_writer_rules;
pub mod measured_index_backfill_rules;
pub mod measured_ledger_rules;
pub mod billing_amount_rules;
pub mod billing_day_rules;
pub mod billing_payload;
pub mod measured_preview_rules;
pub mod measured_transaction_rules;
#[path = "completeness/retry_keys.rs"]
pub mod retry_keys;
pub mod controlled_report_update;
pub mod deployment_capacity;
#[path = "store/model_budget/inventory_budget.rs"]
pub mod inventory_budget;
#[path = "store/model_budget/inventory_linkage.rs"]
pub mod inventory_linkage;
pub mod limits;
pub mod measured_export_payload;
pub mod receipt_authority;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod receipt_query_plan;
#[allow(dead_code, reason = "used by the reporting storage feature")]
mod receipt_window;
pub mod report_admission_rules;
pub mod report_options_rules;
mod report_owner_allocation_rules;
pub use report_owner_allocation_rules::*;
mod report_retirement_rules;
pub use report_retirement_rules::*;
pub mod report_snapshot;
pub mod report_view_admission_rules;
pub mod report_view_finish_rules;
pub mod sandbox_metrics;
pub mod sandbox_usage;
pub mod sandbox_usage_evidence;
mod visitor_allowance;
pub use visitor_allowance::{visitor_launch_day, LaunchAdmissionPolicy};

use cma_types::clock::seconds_from_rfc3339;
#[cfg(test)]
use cma_types::{SandboxId, SubjectId};

#[cfg(feature = "reporting")]
mod store {
    pub mod allocation_buckets;
    pub mod allocation_bucket_schema_bootstrap;
    pub mod allocation_bucket_publication_store;
    pub mod allocation_bucket_worker_store;
    pub mod usage_snapshot_store;
    pub mod on_demand_views;
    pub mod report_schema;
    pub mod report_lifecycle;
    pub mod report_work;
    pub mod report_inventory;
    pub mod report_projection_writer;
    pub mod retained_report_view;
    pub mod scoped_report_reads;
    pub mod usage_record_codec;
    pub mod usage_persistence;
    pub mod usage_batch;
    pub mod usage_save;
    pub mod allocation_cold_range;
    mod allocation_daily_rollup;
    mod bucketed_allocation_range;
    pub use bucketed_allocation_range::BucketReadMetric;
    pub mod allocation_rollup_source;
    pub mod completeness_outcome;
    pub mod measured_delivery;
    pub mod measured_discovery;
    pub mod measured_lease;
    pub mod measured_bridge;
    pub mod measured_export_keys;
    pub mod measured_export_records;
    pub mod measured_freeze;
    pub mod measured_prepare;
    pub mod measured_publication;
    pub mod measured_repair;
    pub mod measured_repair_cli;
    pub mod measured_replay;
    pub mod measured_index;
    pub mod measured_transaction;
    pub mod mongo;
    pub mod billing_authority_format;
    pub mod budget_parent;
    pub mod budget_inventory;
    pub mod admission_capacity_counts;
    pub mod admission_history;
    pub mod budget_baseline;
    pub mod budget_cancellation;
    pub mod budget_counters;
    pub mod budget_counter_accounting;
    pub mod budget_period_storage;
    pub mod budget_stop_authority;
    pub mod budget_stop_source;
    pub mod budget_spend_ledger;
    pub mod budget_requests;
    pub mod budget_evaluation;
    pub mod budget_transitions;
    pub(super) mod daily_budget_read;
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
    ALLOCATION_STATES, CHARTS, CONTROL, GENERATION_FIELD, INVALIDATED_FIELD, JOBS,
    MANIFEST_FIELD, ROWS,
};

#[cfg(feature = "reporting")]
pub mod allocated_capture;
#[cfg(feature = "reporting")]
pub mod allocated_delivery;
#[cfg(feature = "reporting")]
pub mod allocated_inventory;
#[cfg(feature = "reporting")]
pub mod allocated_payload;
#[cfg(feature = "reporting")]
pub mod allocated_project;
#[cfg(feature = "reporting")]
pub mod allocated_producer;
#[cfg(feature = "reporting")]
pub mod allocated_projection;
#[cfg(feature = "reporting")]
pub mod allocated_outbox;
#[cfg(feature = "reporting")]
pub mod allocated_stream_records;
#[cfg(feature = "reporting")]
pub mod allocated_transport;
#[cfg(feature = "reporting")]
pub mod export_transport;
#[cfg(feature = "reporting")]
pub mod export_store;
#[cfg(feature = "reporting")]
pub mod export_worker;
pub mod delivery_worker_rules;
#[cfg(feature = "reporting")]
pub mod billing_lease;
pub mod billing_lease_rules;
#[cfg(feature = "reporting")]
pub mod billing_exporter;
pub mod billing_provider_gate;
pub mod billing_store_rules;
#[cfg(feature = "reporting")]
pub mod billing_storage;
#[cfg(feature = "reporting")]
pub mod nyxid_http;
pub mod nyxid_pagination_rules;
pub mod nyxid_response_rules;
#[cfg(feature = "reporting")]
pub mod nyxid_wire;
#[cfg(feature = "reporting")]
pub mod raw_allocation_event;
#[cfg(feature = "reporting")]
pub use store::{allocation_cold_range, allocation_rollup_source, BucketReadMetric};
#[cfg(feature = "reporting")]
pub use store::allocation_bucket_schema_bootstrap;
#[cfg(feature = "reporting")]
pub use store::allocation_bucket_publication_store;
#[cfg(feature = "reporting")]
pub use store::allocation_bucket_worker_store;
#[cfg(feature = "reporting")]
pub use store::usage_snapshot_store;
#[cfg(feature = "reporting")]
pub use store::on_demand_views;
#[cfg(feature = "reporting")]
pub use store::retained_report_view;
#[cfg(feature = "reporting")]
pub use store::scoped_report_reads;
#[cfg(feature = "reporting")]
pub use store::report_schema;
#[cfg(feature = "reporting")]
pub use store::report_lifecycle;
#[cfg(feature = "reporting")]
pub use store::report_work;
#[cfg(feature = "reporting")]
pub use store::report_inventory;
#[cfg(feature = "reporting")]
pub use store::budget_inventory;
#[cfg(feature = "reporting")]
pub use store::admission_capacity_counts;
#[cfg(feature = "reporting")]
pub use store::admission_history;
#[cfg(feature = "reporting")]
pub use store::{usage_batch, usage_persistence, usage_record_codec, usage_save};
#[cfg(feature = "reporting")]
pub mod report_warmer;
#[cfg(feature = "reporting")]
pub mod allocation_maintenance;
#[cfg(feature = "reporting")]
pub mod report_trace;
#[cfg(feature = "reporting")]
pub mod usage_snapshot_read_rules;
#[cfg(feature = "reporting")]
pub mod metric_bindings;
#[cfg(feature = "reporting")]
pub mod metric_rollups;
#[cfg(feature = "reporting")]
pub mod pool;
#[cfg(feature = "reporting")]
pub mod usage_rollups;

#[cfg(feature = "reporting")]
pub use store::{
    allocation_buckets, budget_baseline, budget_cancellation, budget_counter_accounting, budget_counters,
    budget_evaluation, budget_period_storage, budget_requests, budget_spend_ledger, budget_stop_authority, budget_stop_source, budget_transitions,
    measured_export_keys, measured_export_records, measured_freeze,
    measured_index, measured_prepare, measured_publication, measured_repair, measured_repair_cli, measured_replay, measured_transaction,
    mongo::ReportingStore,
    transaction_scope,
};

#[cfg(feature = "test-support")]
pub use store::usage_reports::read_reference_series;

#[cfg(feature = "test-support")]
pub use store::usage_reports::benchmark_ranked_projections;

#[cfg(feature = "reporting")]
pub use store::completeness_outcome as completeness_outcome_storage;

#[cfg(feature = "reporting")]
pub use store::budget_parent;

#[cfg(feature = "reporting")]
pub use store::usage_reports::ReportNotifications;

#[cfg(feature = "reporting")]
pub use store::usage_reports::snapshot as report_snapshot_storage;

#[cfg(feature = "reporting")]
pub use store::usage_reports::options as report_options_storage;

#[cfg(feature = "reporting")]
pub use store::usage_reports::owner_allocation as report_owner_allocation;

#[cfg(feature = "reporting")]
pub use store::usage_reports::retirement as report_retirement;

#[cfg(feature = "reporting")]
pub use store::usage_reports::view_admission as report_view_admission;
#[cfg(feature = "reporting")]
pub use report_view_admission::ViewAdmission;
#[cfg(feature = "reporting")]
pub use store::usage_reports::ViewFinishRequest;

#[cfg(feature = "reporting")]
pub use store::measured_receipt::{measured_receipt_at, MeasuredReceiptHistory};

#[cfg(feature = "reporting")]
pub use store::daily_budget_read::read_owner_daily_budget;

#[cfg(feature = "reporting")]
pub use store::usage_reports::hydrate_report_owner_names;

#[cfg(feature = "reporting")]
pub use store::billing_authority_format;

#[cfg(feature = "reporting")]
pub use store::measured_delivery as measured_delivery_storage;

#[cfg(feature = "reporting")]
pub use store::measured_discovery as measured_discovery_storage;

#[cfg(feature = "reporting")]
pub use store::measured_lease as measured_lease_storage;

#[cfg(feature = "reporting")]
pub use store::measured_bridge as measured_bridge_storage;
pub mod inventory_snapshot_rules;
pub mod inventory_driver_rules;

pub mod checkpoint_authority_rules;
#[cfg(feature = "reporting")]
pub mod sandbox_usage_checkpoint;

pub mod billing_migration_rules;
#[cfg(feature = "reporting")]
pub mod billing_authority_migration;

pub mod platform_write_coordination;
pub mod platform_write_rules;

pub mod admission_session_rules;
#[cfg(feature = "reporting")]
pub mod admission_sessions;

pub mod fresh_admission_rules;
#[cfg(feature = "reporting")]
pub mod fresh_admission;

pub mod home_room_rules;
#[cfg(feature = "reporting")]
pub mod home_room;

pub mod launch_home_rules;
#[cfg(feature = "reporting")]
pub mod launch_home;

pub mod global_admission_rules;
#[cfg(feature = "reporting")]
pub mod global_home;

pub mod sandbox_owner_quota_rules;
#[cfg(feature = "reporting")]
pub mod sandbox_owner_quota;

#[cfg(feature = "reporting")]
pub mod registration_activation;
#[cfg(feature = "reporting")]
pub mod registration_capacity_reads;
pub mod registration_capacity_rules;
#[cfg(feature = "reporting")]
pub mod registration_capacity_store;
pub mod operator_ceilings_rules;
#[cfg(feature = "reporting")]
pub mod operator_ceilings_store;
pub mod shared_child_capacity_rules;
#[cfg(feature = "reporting")]
pub mod shared_child_capacity;

pub mod request_budget_charge;
pub mod request_budget_outcome;
pub mod request_budget_wait;
#[cfg(feature = "reporting")]
pub mod request_budget_store;

pub mod source_metric_wire;

pub mod fleet_display;
pub mod fleet_summary;

#[cfg(feature = "reporting")]
pub mod report_projection;
pub mod report_projection_rules;
