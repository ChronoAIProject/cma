//! Sandbox operation support, retained runtime inspection, and auxiliary model requests.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod agent_skills;
pub mod agent_worker {
    pub mod settings_recovery;
    pub mod acquisition_backoff;
    pub mod attempt_timing;
    pub mod capacity_reconnect;
    pub mod capacity_reconnect_rules;
    pub mod capacity_request;
    pub mod capacity_rules;
    pub mod cleanup_retry;
    pub mod connection_recovery_progress;
    pub mod create_completion;
    pub mod inspection_park_rules;
    pub mod ledger_telemetry;
    pub mod ownership_pacing_rules;
    pub mod support;
    pub mod reconcile {
        pub mod maintenance;
        pub mod visits;
    }
    pub mod restart_request;
    pub mod restart_rules;
    pub mod retained_connection_rules;
    pub mod scoped_control_rules;
    pub mod skill_publication;
    pub mod skill_publication_rules;
    pub mod skill_request;
    pub mod startup_hold_rules;
    pub mod startup_holds;
    pub mod startup_timing;
}
pub mod funding;
pub mod funding_rules;
pub mod lifecycle_failure;
pub mod live_agent_stopper;
pub mod model_request_budget;
pub mod operation_rules;
pub mod ownership_retry_hint;
pub mod policy;
pub mod reconciliation_binding_holds;
pub mod reconciliation_diagnostics;
pub mod reconciliation_direct_update;
pub mod reconciliation_interruption;
pub mod reconciliation_loss_observation;
pub mod reconciliation_runtime_proof;
pub mod reconciliation_startup_batch;
pub mod reconciliation_startup_targets;
pub mod reconciliation_telemetry;
pub mod reconciliation_telemetry_rules;
pub mod reconciliation_transient;
pub mod reconciliation_updates;
pub mod retained_reaches;
pub mod retained_recovery;
pub mod retry_rules;
pub mod review_rules;
pub mod rules;
pub mod runtime_attachment;
mod runtime_authority_fields;
pub mod runtime_authority_rules;
pub mod runtime_mapping;
pub mod runtime_mapping_rules;
pub mod runtime_proof_rules;
pub mod skill_rules;
pub mod suggestion_response_rules;
pub mod suggestions;
pub mod titles;
pub mod work_retry;
pub mod worker {
    pub mod lifecycle {
        pub mod conversations;
        pub mod pause;
        pub mod pause_rules;
        pub mod publish_active;
        pub mod reopen_owned;
        mod reopen_refusal;
        pub mod reopen_rules;
        pub mod revive;
        mod revive_rules;
        pub mod tombstones;
        pub mod update_quiescence;
        mod update_quiescence_rules;
    }
    pub mod provision_timing;
}

pub mod workspace_worker {
    pub mod authority;
    pub mod authority_rules;
    pub mod config;
    pub mod config_rules;
    pub mod execution;
    pub mod execution_rules;
    pub mod observation_rules;
    pub mod observations;
    pub mod prepared;
    pub mod prepared_rules;
    pub mod receiver_rules;
    pub mod workspace_settlement;
    pub mod workspace_settlement_rules;
}
