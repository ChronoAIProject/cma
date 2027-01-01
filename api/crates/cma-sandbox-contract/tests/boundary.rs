#[path = "boundary/provider_finality.rs"]
mod provider_finality;

#[path = "boundary/provider_connection_routes.rs"]
mod provider_connection_routes;

mod boundary {
    mod authority;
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

#[path = "boundary/workspace_removal.rs"]
mod workspace_removal;

#[path = "boundary/runtime_retirement.rs"]
mod runtime_retirement;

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
