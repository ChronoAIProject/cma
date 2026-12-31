//! Runtime decisions owned by the Agent Manager composition boundary.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod access_config_decision;
mod background_work_decision;
pub mod background;
mod background_decision;
mod background_reservation;
mod billing_config_decision;
mod build_stamp_decision;
mod bundle_part;
pub mod config;
mod config_access_plan;
mod config_list_decision;
mod config_token_order;
mod domain_config_decision;
mod erasure_config;
mod feature_bundle_decision;
mod feature_validation;
mod gateway_config_decision;
pub mod health;
mod health_decision;
mod inventory;
mod inventory_path;
mod migration_selection;
mod observation_decision;
mod process_admission_decision;
mod process_config_decision;
mod process_endpoint_decision;
mod process_selector_decision;
mod producer_oauth_decision;
mod proxy_network_decision;
pub mod producer_token;
mod provider_relay_decision;
mod restart;
pub mod runtime_migration;
mod scalar_config_decision;
pub mod shutdown;
mod startup_gate_decision;
pub mod startup_timing;
mod startup_timing_decision;
pub mod telemetry;
mod worker_state_decision;
pub mod worker_supervision;

pub use health_decision::{
    dependency_failure, readiness_failure, within_startup_grace, worker_is_available,
    MAX_CHECK_AGE_SECONDS,
};
pub use inventory::inventory_route;
pub use migration_selection::select_migration_entry;
pub use restart::{
    failure_within_restart_window, next_backoff, restart_backoff, restart_delay,
    RESTART_WINDOW_SECONDS,
};

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");
