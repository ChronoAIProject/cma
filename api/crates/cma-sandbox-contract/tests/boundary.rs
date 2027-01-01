#[path = "boundary/provider_finality.rs"]
mod provider_finality;

#[path = "boundary/provider_connection_routes.rs"]
mod provider_connection_routes;

mod boundary {
    mod decisions;
    mod errors;
    mod metrics_export;
    mod metrics_export_contract;
    mod metrics_selection;
    mod native_authority;
    mod raw_series_access;
    mod values;
    mod wire_port;
}

#[path = "boundary/inventory_cursor.rs"]
mod inventory_cursor;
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
#[path = "boundary/workspace_removal.rs"]
mod workspace_removal;

#[path = "boundary/runtime_retirement.rs"]
mod runtime_retirement;
#[path = "boundary/ingress_custody.rs"]
mod ingress_custody;

#[path = "boundary/inspection_admission.rs"]
mod inspection_admission;
