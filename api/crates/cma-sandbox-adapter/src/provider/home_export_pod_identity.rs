#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_pod_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportPodMetadata<'a> {
    pub name: Option<&'a str>,
    pub namespace: Option<&'a str>,
    pub owner_count: usize,
    pub controller: Option<&'a str>,
    pub application: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_pod_metadata_rule(
    expected_name, expected_namespace, controller, observed, matches
)))]
pub fn export_pod_metadata_matches(
    expected_name: Option<&str>,
    expected_namespace: Option<&str>,
    controller: &str,
    observed: ExportPodMetadata<'_>,
) -> bool {
    observed.name == expected_name
        && observed.namespace == expected_namespace
        && observed.owner_count == 0
        && observed.controller == Some(controller)
        && observed.application == Some("cma-snapshot-export")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExportPodIsolation {
    pub automount_service_account: Option<bool>,
    pub enable_service_links: Option<bool>,
    pub host_network: Option<bool>,
    pub host_pid: Option<bool>,
    pub host_ipc: Option<bool>,
    pub share_process_namespace: Option<bool>,
    pub ephemeral_containers: usize,
    pub image_pull_secrets: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_pod_isolation_rule(observed, matches)))]
pub fn export_pod_isolation_matches(observed: ExportPodIsolation) -> bool {
    observed.automount_service_account == Some(false)
        && observed.enable_service_links == Some(false)
        && observed.host_network != Some(true)
        && observed.host_pid != Some(true)
        && observed.host_ipc != Some(true)
        && observed.share_process_namespace != Some(true)
        && observed.ephemeral_containers == 0
        && observed.image_pull_secrets == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExportPodExecution<'a> {
    pub restart_policy: Option<&'a str>,
    pub active_deadline_seconds: Option<i64>,
    pub termination_grace_period_seconds: Option<i64>,
    pub service_account_name: Option<&'a str>,
    pub runtime_class_name: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_pod_execution_rule(expected, observed, matches)))]
pub fn export_pod_execution_matches(
    expected: ExportPodExecution<'_>,
    observed: ExportPodExecution<'_>,
) -> bool {
    expected.restart_policy == observed.restart_policy
        && expected.active_deadline_seconds == observed.active_deadline_seconds
        && expected.termination_grace_period_seconds == observed.termination_grace_period_seconds
        && expected.service_account_name == observed.service_account_name
        && expected.runtime_class_name == observed.runtime_class_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_pod_annotations_rule(expected, observed, matches)))]
pub fn export_pod_annotations_match(
    expected: (Option<&str>, Option<&str>),
    observed: (Option<&str>, Option<&str>),
) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures export_pod_checks_rule(
    expected_annotations, observed_annotations, expected, observed, isolation, matches
)))]
pub fn export_pod_checks_match(
    expected_annotations: (Option<&str>, Option<&str>),
    observed_annotations: (Option<&str>, Option<&str>),
    expected: ExportPodExecution<'_>,
    observed: ExportPodExecution<'_>,
    isolation: ExportPodIsolation,
) -> bool {
    export_pod_annotations_match(expected_annotations, observed_annotations)
        && export_pod_execution_matches(expected, observed)
        && export_pod_isolation_matches(isolation)
}
