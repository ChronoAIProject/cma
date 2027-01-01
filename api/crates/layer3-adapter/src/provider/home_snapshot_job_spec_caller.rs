use k8s_openapi::api::core::v1::Pod;

use cma_sandbox_adapter::home_snapshot_job_spec::{
    desired_export_pod, export_pod_name, HomeExportJobInputs,
};
pub(super) use cma_sandbox_adapter::home_snapshot_job_spec::LABEL;

use crate::{AdapterError, HomeSnapshotExportJobRequest, Result};

// formal: blocked — Derive the Pod name from the canonical typed request digest. | Sandbox Contract request encoding and Sandbox Adapter export_pod_name | Pass the exact digest and retain the original refusal. | provider::home_volumes::snapshot_jobs::tests::schedule_replays_one_pending_export_and_observes_ready_without_repeating_work
pub(super) fn name(request: &HomeSnapshotExportJobRequest) -> Result<String> {
    export_pod_name(&request.computed_sha256()?).ok_or_else(invalid)
}

// formal: blocked — Build the Pod from the original request and canonical projections. | Sandbox Contract validation, Serde and Sandbox Adapter desired_export_pod | Preserve validation and provider scope before rendering. | provider::home_volumes::snapshot_jobs::tests::pod_mounts_only_snapshot_input_and_has_no_user_or_cluster_credentials
pub(super) fn desired(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotExportJobRequest,
) -> Result<Pod> {
    request.validate()?;
    super::super::identity::validate_scope(namespace, controller)?;
    let digest = request.computed_sha256()?;
    let request_json = serde_json::to_string(request).map_err(|_| invalid())?;
    let export_json = serde_json::to_string(&request.export).map_err(|_| invalid())?;
    desired_export_pod(HomeExportJobInputs {
        namespace,
        controller,
        image: &request.image,
        digest: &digest,
        volume_reference: &request.view.volume_reference,
        request_json: &request_json,
        export_json: &export_json,
    })
    .map_err(|_| invalid())
}

// formal: no decision — Construct the original Pod identity refusal.
pub(super) fn invalid() -> AdapterError {
    AdapterError::Rejected(
        "snapshot exporter Pod identity or execution contract is inconsistent".into(),
    )
}
