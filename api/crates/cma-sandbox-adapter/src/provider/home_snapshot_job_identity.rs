use k8s_openapi::api::core::v1::{ContainerStatus, Pod, PodSpec};
use kube::ResourceExt;

use super::{
    home_export_job_shape::export_shapes_match,
    home_export_phase::{
        home_export_phase, ExportContainerStatus, ExportPhase, ExportPodStatus, ExportRoster,
    },
    home_export_pod_identity::{
        export_pod_checks_match, export_pod_metadata_matches, ExportPodExecution,
        ExportPodIsolation, ExportPodMetadata,
    },
    home_export_pod_projection::export_pod_shape,
    home_snapshot_job_manifest::{DIGEST, INPUT, LABEL},
};

#[derive(Debug)]
pub enum ExportIdentityError<E> {
    Refused,
    Record(E),
}

// formal: no decision — Borrow the original canonical job request annotation.
pub fn recorded_job_request(pod: &Pod) -> Option<&str> {
    pod.annotations()
        .get(super::home_snapshot_job_manifest::REQUEST)
        .map(String::as_str)
}

// formal: core — Preserve metadata and recorded request priority, then qualify the fixed fields before building the full shape. | provider::home_export_pod_identity::export_pod_checks_match
pub fn validate_export_pod<E>(
    desired: &Pod,
    pod: &Pod,
    controller: &str,
    matches_request: impl FnOnce() -> Result<(), E>,
) -> Result<(), ExportIdentityError<E>> {
    let expected = desired.spec.as_ref().ok_or(ExportIdentityError::Refused)?;
    let actual = pod.spec.as_ref().ok_or(ExportIdentityError::Refused)?;
    let annotations = pod
        .metadata
        .annotations
        .as_ref()
        .ok_or(ExportIdentityError::Refused)?;
    let metadata = ExportPodMetadata {
        name: pod.metadata.name.as_deref(),
        namespace: pod.metadata.namespace.as_deref(),
        owner_count: pod
            .metadata
            .owner_references
            .as_deref()
            .unwrap_or_default()
            .len(),
        controller: pod.labels().get(LABEL).map(String::as_str),
        application: pod
            .labels()
            .get("app.kubernetes.io/name")
            .map(String::as_str),
    };
    if !export_pod_metadata_matches(
        desired.metadata.name.as_deref(),
        desired.metadata.namespace.as_deref(),
        controller,
        metadata,
    ) {
        return Err(ExportIdentityError::Refused);
    }
    matches_request().map_err(ExportIdentityError::Record)?;
    if !export_pod_checks_match(
        (
            desired.annotations().get(DIGEST).map(String::as_str),
            desired.annotations().get(INPUT).map(String::as_str),
        ),
        (
            annotations.get(DIGEST).map(String::as_str),
            annotations.get(INPUT).map(String::as_str),
        ),
        execution(expected),
        execution(actual),
        ExportPodIsolation {
            automount_service_account: actual.automount_service_account_token,
            enable_service_links: actual.enable_service_links,
            host_network: actual.host_network,
            host_pid: actual.host_pid,
            host_ipc: actual.host_ipc,
            share_process_namespace: actual.share_process_namespace,
            ephemeral_containers: actual
                .ephemeral_containers
                .as_deref()
                .unwrap_or_default()
                .len(),
            image_pull_secrets: actual
                .image_pull_secrets
                .as_deref()
                .unwrap_or_default()
                .len(),
        },
    ) {
        return Err(ExportIdentityError::Refused);
    }
    // Build the full projections only after the fixed fields match.
    if !export_shapes_match(&export_pod_shape(expected), &export_pod_shape(actual)) {
        return Err(ExportIdentityError::Refused);
    }
    Ok(())
}

// formal: no decision — Borrow each scalar execution setting from the actual Pod spec.
fn execution(spec: &PodSpec) -> ExportPodExecution<'_> {
    ExportPodExecution {
        restart_policy: spec.restart_policy.as_deref(),
        active_deadline_seconds: spec.active_deadline_seconds,
        termination_grace_period_seconds: spec.termination_grace_period_seconds,
        service_account_name: spec.service_account_name.as_deref(),
        runtime_class_name: spec.runtime_class_name.as_deref(),
    }
}

// formal: core — Classify the provider phase and the complete init and transfer status rosters. | provider::home_export_phase::home_export_phase
pub fn export_pod_phase(pod: &Pod) -> ExportPhase {
    let deleting = pod.metadata.deletion_timestamp.is_some();
    let Some(status) = pod.status.as_ref() else {
        return home_export_phase(deleting, None);
    };
    let initial = status
        .init_container_statuses
        .as_deref()
        .unwrap_or_default();
    let transfer = status.container_statuses.as_deref().unwrap_or_default();
    home_export_phase(
        deleting,
        Some(ExportPodStatus {
            phase: status.phase.as_deref(),
            initial: ExportRoster {
                count: initial.len(),
                first: initial.first().map(project_status),
            },
            transfer: ExportRoster {
                count: transfer.len(),
                first: transfer.first().map(project_status),
            },
        }),
    )
}

// formal: no decision — Borrow each Kubernetes status observation for the phase rule.
fn project_status(container: &ContainerStatus) -> ExportContainerStatus<'_> {
    let state = container.state.as_ref();
    ExportContainerStatus {
        name: &container.name,
        restart_count: container.restart_count,
        ready: container.ready,
        running: state.and_then(|state| state.running.as_ref()).is_some(),
        exit_code: state
            .and_then(|state| state.terminated.as_ref())
            .map(|state| state.exit_code),
    }
}
