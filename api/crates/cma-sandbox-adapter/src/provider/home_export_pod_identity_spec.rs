verus! {

pub open spec fn same_export_pod_field(expected: Option<&str>, observed: Option<&str>) -> bool {
    match (expected, observed) {
        (None, None) => true,
        (Some(expected), Some(observed)) => expected@ == observed@,
        _ => false,
    }
}

pub open spec fn export_pod_metadata_rule(
    expected_name: Option<&str>, expected_namespace: Option<&str>, controller: &str,
    observed: ExportPodMetadata, matches: bool,
) -> bool {
    matches <==> (same_export_pod_field(expected_name, observed.name)
        && same_export_pod_field(expected_namespace, observed.namespace)
        && observed.owner_count == 0
        && same_export_pod_field(Some(controller), observed.controller)
        && same_export_pod_field(Some("cma-snapshot-export"), observed.application))
}

pub open spec fn export_pod_isolation_rule(observed: ExportPodIsolation, matches: bool) -> bool {
    matches <==> (observed.automount_service_account == Some(false)
        && observed.enable_service_links == Some(false)
        && observed.host_network != Some(true) && observed.host_pid != Some(true)
        && observed.host_ipc != Some(true) && observed.share_process_namespace != Some(true)
        && observed.ephemeral_containers == 0 && observed.image_pull_secrets == 0)
}


pub open spec fn export_pod_execution_rule(
    expected: ExportPodExecution, observed: ExportPodExecution, matches: bool,
) -> bool {
    matches <==> (same_export_pod_field(expected.restart_policy, observed.restart_policy)
        && expected.active_deadline_seconds == observed.active_deadline_seconds
        && expected.termination_grace_period_seconds == observed.termination_grace_period_seconds
        && same_export_pod_field(expected.service_account_name, observed.service_account_name)
        && same_export_pod_field(expected.runtime_class_name, observed.runtime_class_name))
}

pub open spec fn export_pod_annotations_rule(
    expected: (Option<&str>, Option<&str>), observed: (Option<&str>, Option<&str>), matches: bool,
) -> bool {
    matches <==> (same_export_pod_field(expected.0, observed.0)
        && same_export_pod_field(expected.1, observed.1))
}

pub open spec fn export_pod_checks_rule(
    expected_annotations: (Option<&str>, Option<&str>),
    observed_annotations: (Option<&str>, Option<&str>),
    expected: ExportPodExecution<'_>,
    observed: ExportPodExecution<'_>,
    isolation: ExportPodIsolation,
    matches: bool,
) -> bool {
    matches <==> (export_pod_annotations_rule(expected_annotations, observed_annotations, true)
        && export_pod_execution_rule(expected, observed, true)
        && export_pod_isolation_rule(isolation, true))
}

}
