mod boundary {
    mod authority;
    mod decisions;
    mod errors;
    mod home_receipt;
    mod home_snapshot_authority;
    mod home_snapshot_job;
    mod home_provision;
    mod home_validation;
    mod metrics_export;
    mod metrics_export_contract;
    mod metrics_selection;
    mod native_network;
    mod native_pool;
    mod raw_series_access;
    mod values;
    mod wire_port;
}

#[path = "boundary/file_receiver_retry.rs"]
mod file_receiver_retry;

#[path = "boundary/provider_connection_routes.rs"]
mod provider_connection_routes;

#[path = "boundary/file_read_scope.rs"]
mod file_read_scope;

#[path = "boundary/workspace_prepare_observation.rs"]
mod workspace_prepare_observation;

#[path = "boundary/deliverable_output.rs"]
mod deliverable_output;

#[path = "boundary/runtime_startup.rs"]
mod runtime_startup;

#[path = "boundary/tool_diff.rs"]
mod tool_diff;

#[path = "boundary/ingress_custody.rs"]
mod ingress_custody;

#[path = "boundary/warm_pool_qualification.rs"]
mod warm_pool_qualification;

#[path = "boundary/receiver_settlement.rs"]
mod receiver_settlement;
