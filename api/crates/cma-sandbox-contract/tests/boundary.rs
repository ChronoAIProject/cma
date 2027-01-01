#[path = "boundary/adapter_defaults.rs"]
mod adapter_defaults;

#[path = "boundary/provider_finality.rs"]
mod provider_finality;

#[path = "boundary/provider_connection_routes.rs"]
mod provider_connection_routes;

mod boundary {
    mod capabilities;
    mod authority;
    mod decisions;
    mod errors;
    mod metrics_export;
    mod metrics_export_contract;
    mod metrics_selection;
    mod native_authority;
    mod native_pool;
    mod raw_series_access;
    mod values;
    mod wire_port;
}

#[path = "boundary/inventory_cursor.rs"]
mod inventory_cursor;

#[path = "boundary/workspace_removal.rs"]
mod workspace_removal;

#[path = "boundary/runtime_retirement.rs"]
mod runtime_retirement;
#[path = "boundary/inspection_admission.rs"]
mod inspection_admission;

#[path = "boundary/receiver_settlement.rs"]
mod receiver_settlement;

#[path = "boundary/receiver_failure.rs"]
mod receiver_failure;

#[path = "boundary/home_receipts.rs"]
mod home_receipts;

#[path = "boundary/home_snapshot.rs"]
mod home_snapshot;

#[path = "boundary/home_snapshot_job.rs"]
mod home_snapshot_job;

#[path = "boundary/home_snapshot_view.rs"]
mod home_snapshot_view;

#[path = "boundary/home_volume.rs"]
mod home_volume;

#[path = "boundary/ingress_custody.rs"]
mod ingress_custody;

#[path = "boundary/home_volume_policy.rs"]
mod home_volume_policy;

#[path = "boundary/ingress_root_storage.rs"]
mod ingress_root_storage;

#[path = "boundary/ingress_diagnostic_text.rs"]
mod ingress_diagnostic_text;

#[path = "boundary/ingress_failure.rs"]
mod ingress_failure;

#[path = "boundary/runtime_output_ack_error.rs"]
mod runtime_output_ack_error;

#[path = "boundary/released_runtime.rs"]
mod released_runtime;
#[path = "boundary/sizing_rules.rs"]
mod sizing_rules;

#[path = "boundary/runtime_output_rules.rs"]
mod runtime_output_rules;
#[path = "boundary/file_receiver_retry.rs"]
mod file_receiver_retry;

#[path = "boundary/deliverable_output.rs"]
mod deliverable_output;

#[path = "boundary/file_read_scope.rs"]
mod file_read_scope;

#[path = "boundary/tool_diff.rs"]
mod tool_diff;

#[path = "boundary/workspace_prepare_observation.rs"]
mod workspace_prepare_observation;

#[path = "boundary/custody_rules.rs"]
mod custody_rules;

#[path = "boundary/ingress_watch.rs"]
mod ingress_watch;

#[path = "boundary/admission_rules.rs"]
mod admission_rules;

#[path = "boundary/admitted_error.rs"]
mod admitted_error;

#[path = "boundary/conversation_delivery_rules.rs"]
mod conversation_delivery_rules;

#[path = "boundary/runtime_startup.rs"]
mod runtime_startup;

#[path = "boundary/warm_pool_qualification.rs"]
mod warm_pool_qualification;

#[path = "boundary/home_receipt.rs"]
mod home_receipt;

#[path = "boundary/prompt_permission.rs"]
mod prompt_permission;
