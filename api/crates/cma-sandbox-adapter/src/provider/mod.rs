//! Provider lifecycle, runtime finality, and Home volume operations.

pub mod client;
pub mod client_api;
pub mod reclaimer_api;

pub use client_api::{ProviderDeleteTarget, SandboxClient};
pub use reclaimer_api::{dispatch_marker, BatchSandboxReclaimer, DISPATCH_LABEL};

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
#[cfg(test)]
mod reclaimer_tests;
pub mod client_policy;
pub mod response_policy;
pub mod runtime_dispatch_policy;
pub mod reclaimer_capture_scope;
pub mod reclaimer_capture_fields;
pub mod reclaimer_delete_failure;
pub mod reclaimer_confirmation;
pub mod home_snapshot_identity;
pub mod home_snapshots;
pub mod home_snapshot_capture_progress;
pub mod home_snapshot_identity_policy;
pub mod home_volume_identity;
pub mod home_volume_identity_policy;
pub mod home_volume_store_policy;
pub mod home_volumes;
mod home_volumes_api;
pub use home_volumes_api::PersistentHomeVolumes;
pub(crate) use home_volumes_api::rollback_authority_fields;
pub mod home_snapshot_view_identity;
pub mod home_snapshot_views;
pub mod home_view_lifecycle_policy;
pub mod home_snapshot_view_policy;
pub mod home_snapshot_jobs;
pub mod home_export_job_release_policy;
pub mod home_snapshot_job_cleanup;
pub mod home_export_observation_policy;
pub mod home_export_transfer_policy;
pub mod home_snapshot_job_transfer;
pub mod home_export_job_shape;
pub mod home_export_phase;
pub mod home_export_pod_identity;
mod home_export_pod_projection;
pub mod home_snapshot_job_identity;
pub mod home_creation_policy;
pub mod home_delete_policy;
pub mod home_finality_receipts;
pub mod home_export_job_name;
pub mod home_inventory;
pub mod home_inventory_policy;
pub mod home_native_recovery;
pub mod home_native_recovery_policy;
pub mod home_original_claim;
pub mod home_snapshot_job_manifest;
pub mod metadata;
pub mod model;
pub mod model_policy;
pub mod volume_policy;
pub mod volumes;
pub mod reclaimer;
pub mod reclaimer_refresh;

#[cfg(test)]
pub(crate) use model::ProviderImage;
pub(crate) use model::{ProviderSandbox, ProviderSandboxRequest};
pub(crate) use volumes::{ProviderPersistentVolumeClaim, ProviderVolume};
