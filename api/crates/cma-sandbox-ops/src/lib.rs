//! Sandbox operation support, retained runtime inspection, and auxiliary model requests.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod agent_process_proof;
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
    pub mod direct_open_rules;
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
pub mod capacity_scheduler;
pub mod capacity_scheduler_rules;
pub mod credential_fingerprint;
pub mod credential_material;
pub mod credential_material_rules;
pub mod funding;
pub mod funding_rules;
pub mod funding_wire_rules;
pub mod home_retirement;
pub mod home_retirement_rules;
pub mod lifecycle_failure;
pub mod live_agent_stopper;
pub mod model_request_budget;
pub mod native_retire;
pub mod operation_rules;
pub mod outbox_attempt;
pub mod outbox_authority_rules;
pub mod outbox_channel;
pub mod outbox_credential_rules;
pub mod outbox_debt_rules;
pub mod outbox_finality_rules;
pub mod outbox_home;
pub mod outbox_home_rules;
pub mod outbox_metrics;
pub mod outbox_rules;
pub mod outbox_settlement_rules;
pub mod ownership_retry_hint;
pub mod policy;
pub mod pool_cleanup;
pub mod pool_cleanup_rules;
pub mod provenance_backfill;
pub mod provenance_backfill_rules;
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
pub mod retained_control_rules;
pub mod retained_reaches;
pub mod retained_recovery;
pub mod retirement_rules;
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
pub mod unpublished_recovery_rules;
pub mod unpublished_recovery_source;
pub mod work_retry;
pub mod worker {
    pub mod adapter_failure;
    pub mod authority_rules;
    pub mod bootstrap_rules;
    #[cfg(test)]
    mod claim_guard_tests;
    pub mod credential_policy;
    pub mod credential_rotation;
    pub mod credential_rules;
    pub mod failure;
    pub mod failure_rules;
    pub mod home;
    pub mod initial_runtime;
    pub mod install_failure;
    pub mod installing_publication;
    pub mod prepared_create_rules;
    pub mod prepared_rollback;
    pub mod startup_hold;
    pub mod lifecycle {
        pub mod conversations;
        pub mod pause;
        pub mod pause_rules;
        pub mod publish_active;
        pub mod reopen_owned;
        pub mod reopen_publication;
        mod reopen_refusal;
        pub mod image_update_admission;
        pub mod image_update_refusal;
        pub mod image_update_reopen;
        pub mod reopen_rules;
        pub mod revive;
        mod revive_rules;
        pub mod tombstones;
        pub mod update_quiescence;
        mod update_quiescence_rules;
    }
    pub mod provision_timing;
    pub mod retry;
    pub mod retry_rules;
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
