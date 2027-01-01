use cma_sandbox_adapter::{
    home_export_job_shape::export_shapes_match,
    home_export_phase::ExportPhase,
    home_snapshot_job_identity::{
        export_pod_phase, recorded_job_request, validate_export_pod, ExportIdentityError,
    },
};
use k8s_openapi::api::core::v1::Pod;

use super::spec::{self, invalid};
use crate::{
    HomeSnapshotExportJobPhase as Phase, HomeSnapshotExportJobReceipt,
    HomeSnapshotExportJobRequest, Result,
};

#[path = "home_snapshot_job_authority_fields.rs"]
mod authority;

// formal: no decision — Decode the exact original recorded typed job.
pub(super) fn recorded_request(pod: &Pod) -> Result<HomeSnapshotExportJobRequest> {
    serde_json::from_str(recorded_job_request(pod).ok_or_else(invalid)?).map_err(|_| invalid())
}

// formal: blocked — Verify the observed Pod against the canonical manifest and typed request. | Kubernetes Pod and Sandbox Adapter validate_export_pod | Preserve typed request and manifest qualification before constructing the original receipt. | provider::home_volumes::snapshot_jobs::tests::exporter_observation_preserves_structural_policy_and_original_request_spelling
pub(super) fn receipt(
    namespace: &str,
    controller: &str,
    request: &HomeSnapshotExportJobRequest,
    pod: &Pod,
) -> Result<HomeSnapshotExportJobReceipt> {
    let desired = spec::desired(namespace, controller, request)?;
    validate_export_pod(&desired, pod, controller, || {
        let recorded = recorded_request(pod)?;
        if !export_shapes_match(
            &authority::export_job_authority_fields(request),
            &authority::export_job_authority_fields(&recorded),
        ) {
            return Err(invalid());
        }
        Ok(())
    })
    .map_err(|error| match error {
        ExportIdentityError::Refused => invalid(),
        ExportIdentityError::Record(error) => error,
    })?;
    let receipt = HomeSnapshotExportJobReceipt {
        request_sha256: request.computed_sha256()?,
        pod_reference: spec::name(request)?,
        pod_generation: pod.metadata.uid.clone().ok_or_else(invalid)?,
    };
    receipt.validate_for(request)?;
    Ok(receipt)
}

// formal: blocked — Translate the checked provider phase into the original snapshot job outcome. | Sandbox Adapter export_pod_phase and Sandbox Contract HomeSnapshotExportJobPhase | Forward the actual provider observation and preserve the exact translated outcome. | provider::home_volumes::snapshot_jobs::tests::exporter_phase_requires_the_actual_full_status_count
pub(super) fn phase(pod: &Pod) -> Result<Phase> {
    phase_result(export_pod_phase(pod))
}

// formal: blocked — Map all original provider phases and exact refusal payloads. | Layer 3 AdapterError and Sandbox Contract HomeSnapshotExportJobPhase | Preserve both provider errors and all four job phases. | provider::home_volumes::snapshot_jobs::identity::raw_export_phase_preserves_every_variant
fn phase_result(phase: ExportPhase) -> Result<Phase> {
    match phase {
        ExportPhase::RemovalPending => Err(crate::AdapterError::Unavailable(
            "snapshot exporter removal is pending".into(),
        )),
        ExportPhase::Invalid => Err(invalid()),
        ExportPhase::Pending => Ok(Phase::Pending),
        ExportPhase::Exporting => Ok(Phase::Exporting),
        ExportPhase::Ready => Ok(Phase::Ready),
        ExportPhase::Failed => Ok(Phase::Failed),
    }
}

#[cfg(test)]
#[test]
fn raw_export_phase_preserves_every_variant() {
    for (source, expected) in [
        (ExportPhase::Pending, Phase::Pending),
        (ExportPhase::Exporting, Phase::Exporting),
        (ExportPhase::Ready, Phase::Ready),
        (ExportPhase::Failed, Phase::Failed),
    ] {
        assert_eq!(phase_result(source).unwrap(), expected);
    }
    assert!(
        matches!(phase_result(ExportPhase::RemovalPending), Err(crate::AdapterError::Unavailable(detail)) if detail == "snapshot exporter removal is pending")
    );
    assert!(
        matches!(phase_result(ExportPhase::Invalid), Err(crate::AdapterError::Rejected(detail)) if detail == "snapshot exporter Pod identity or execution contract is inconsistent")
    );
}
