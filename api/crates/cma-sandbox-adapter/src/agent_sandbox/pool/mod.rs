//! Native Sandbox pool provider policies.

pub mod claim_admission;
pub mod legacy_home;
pub mod legacy_home_policy;
pub mod association;
pub mod claim_inventory;
pub mod claim_inventory_policy;
pub mod claims;
pub mod claims_policy;
pub mod cleanup_inventory;
pub mod cleanup_inventory_policy;
pub mod reconciliation_policy;
pub mod home_recovery_policy;
pub mod home_origin_policy;
pub mod native_home_adoption;
pub mod native_home_adoption_policy;
pub mod native_pvc;
pub mod native_pvc_policy;
pub mod native_home_recovery;
pub mod pod_policy;
pub mod pod_policy_rules;
pub mod native_vct_recovery_policy;
pub mod recovery;
pub mod metric_controller;
pub mod metric_controller_policy;
pub mod model_records;
pub mod spec_admission;
pub mod model_records_policy;
pub mod model_verify;
pub mod model_verify_policy;
pub mod quantity;
pub mod retiring_pod;
pub mod retiring_pod_policy;
pub mod v2_trace;

pub const OWNER_LABEL: &str = "cma/control-plane";
pub const NATIVE_HOME_ANNOTATION: &str = "cma/native-home-origin";
pub mod native_home_snapshot_policy;
pub mod native_home_snapshot_validation;
pub mod native_home_snapshots;
pub mod native_home_store;
pub mod native_home_store_policy;

pub mod runtime_upgrade_policy;
pub mod management_status;
pub mod management_status_policy;
pub mod management_inventory;
pub mod management_inventory_policy;
pub mod management_selection;
pub mod management_definition;
pub mod management_observation;
pub mod management_seed;
pub mod management_target;
pub mod management_target_policy;
pub mod management_plan_policy;
pub mod claim_guard;
pub mod pool_claim_guard_policy;

pub mod native_proof;
pub mod native_proof_policy;

pub mod reflector_cache;
pub mod reflector_cache_policy;
pub mod reflector_watch;
pub mod reflector_watch_policy;
pub mod discovery_policy;

pub mod static_network_policy;
pub mod static_network_policy_rules;
pub mod home_annotation_patch;
pub mod home_annotation_patch_policy;
pub mod home_annotation_watch;
pub mod home_annotation_watch_policy;

pub mod runtime_rendering;
pub mod runtime_admission;
pub mod runtime_admission_policy;
pub mod runtime_rendering_policy;
pub mod v2_claim_ownership;
pub mod v2_claim_ownership_policy;

#[cfg(feature = "test-support")]
pub mod retained_runtime_fixture;
pub mod cleanup_pod_metadata;
pub mod cleanup_pod_metadata_policy;
pub mod cleanup;
pub mod cleanup_policy;
pub mod create_rollback;
pub mod create_rollback_policy;
pub mod home_inventory;
pub mod home_inventory_policy;

pub mod sandbox_census;
pub mod sandbox_census_policy;

pub mod v2_cleanup;
mod v2_cleanup_observations;
pub mod v2_cleanup_policy;

pub mod reconciliation;
