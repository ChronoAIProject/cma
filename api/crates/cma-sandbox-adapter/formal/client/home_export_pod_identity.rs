use cma_sandbox_adapter::home_export_pod_identity::*;
use vstd::prelude::*;

verus! {

pub fn check_export_pod_metadata(
    name: Option<&str>, namespace: Option<&str>, controller: &str, observed: ExportPodMetadata<'_>,
) {
    let accepted = export_pod_metadata_matches(name, namespace, controller, observed);
    let ghost changed_name = (name is Some) != (observed.name is Some)
        || (name is Some && observed.name is Some && name->Some_0@ != observed.name->Some_0@);
    let ghost changed_namespace = (namespace is Some) != (observed.namespace is Some)
        || (namespace is Some && observed.namespace is Some && namespace->Some_0@ != observed.namespace->Some_0@);
    assert(!accepted == (changed_name || changed_namespace || observed.owner_count > 0 // checks export_pod_metadata_rule with home_export_pod_identity::check_export_pod_metadata in home_export_job_identity::snapshot_export_manifest_keeps_expected_identity_and_isolation
        || observed.controller is None || observed.controller->Some_0@ != controller@
        || observed.application is None || observed.application->Some_0@ != "cma-snapshot-export"@));
    proof { reveal_strlit("pod"); reveal_strlit("native"); reveal_strlit("ctl");
        reveal_strlit("cma-snapshot-export"); reveal_strlit("foreign"); }
    let exact = ExportPodMetadata { name: Some("pod"), namespace: Some("native"),
        owner_count: 0, controller: Some("ctl"), application: Some("cma-snapshot-export") };
    let owned = ExportPodMetadata { owner_count: 1, ..exact };
    let foreign = ExportPodMetadata { controller: Some("foreign"), ..exact };
    let good = export_pod_metadata_matches(Some("pod"), Some("native"), "ctl", exact);
    let external_owner = export_pod_metadata_matches(Some("pod"), Some("native"), "ctl", owned);
    let wrong_controller = export_pod_metadata_matches(Some("pod"), Some("native"), "ctl", foreign);
    assert(good && !external_owner && !wrong_controller);
}

pub fn check_export_pod_isolation(observed: ExportPodIsolation) {
    let accepted = export_pod_isolation_matches(observed);
    assert(!accepted == (observed.automount_service_account != Some(false) // checks export_pod_isolation_rule with home_export_pod_identity::check_export_pod_isolation in home_export_job_identity::snapshot_export_manifest_keeps_expected_identity_and_isolation
        || observed.enable_service_links != Some(false)
        || observed.host_network == Some(true) || observed.host_pid == Some(true)
        || observed.host_ipc == Some(true) || observed.share_process_namespace == Some(true)
        || observed.ephemeral_containers > 0 || observed.image_pull_secrets > 0));
    let good = ExportPodIsolation { automount_service_account: Some(false),
        enable_service_links: Some(false), host_network: None, host_pid: Some(false),
        host_ipc: None, share_process_namespace: None, ephemeral_containers: 0, image_pull_secrets: 0 };
    let credentials = ExportPodIsolation { automount_service_account: None, ..good };
    let cluster_network = ExportPodIsolation { host_network: Some(true), ..good };
    let allowed = export_pod_isolation_matches(good);
    let no_default = export_pod_isolation_matches(credentials);
    let no_host = export_pod_isolation_matches(cluster_network);
    assert(allowed && !no_default && !no_host);
}


pub fn check_export_pod_execution(expected: ExportPodExecution<'_>, observed: ExportPodExecution<'_>) {
    let accepted = export_pod_execution_matches(expected, observed);
    let ghost restart = expected.restart_policy;
    let ghost restart_actual = observed.restart_policy;
    let ghost account = expected.service_account_name;
    let ghost account_actual = observed.service_account_name;
    let ghost class = expected.runtime_class_name;
    let ghost class_actual = observed.runtime_class_name;
    assert(!accepted == (expected.active_deadline_seconds != observed.active_deadline_seconds // checks export_pod_execution_rule with home_export_pod_identity::check_export_pod_execution in home_export_job_identity::snapshot_export_manifest_keeps_expected_identity_and_isolation
        || expected.termination_grace_period_seconds != observed.termination_grace_period_seconds
        || (restart is Some) != (restart_actual is Some)
        || (restart is Some && restart_actual is Some && restart->Some_0@ != restart_actual->Some_0@)
        || (account is Some) != (account_actual is Some)
        || (account is Some && account_actual is Some && account->Some_0@ != account_actual->Some_0@)
        || (class is Some) != (class_actual is Some)
        || (class is Some && class_actual is Some && class->Some_0@ != class_actual->Some_0@)));
    proof { reveal_strlit("Never"); reveal_strlit("default"); reveal_strlit("gvisor"); }
    let exact = ExportPodExecution { restart_policy: Some("Never"),
        active_deadline_seconds: Some(7200), termination_grace_period_seconds: Some(1),
        service_account_name: Some("default"), runtime_class_name: Some("gvisor") };
    let timing = ExportPodExecution { termination_grace_period_seconds: Some(10), ..exact };
    let missing_class = ExportPodExecution { runtime_class_name: None, ..exact };
    let matches = export_pod_execution_matches(exact, exact);
    let other_timing = export_pod_execution_matches(exact, timing);
    let no_class = export_pod_execution_matches(exact, missing_class);
    assert(matches && !other_timing && !no_class);
}

pub fn check_export_pod_annotations(
    original_digest: Option<&str>, original_input: Option<&str>,
    stored_digest: Option<&str>, stored_input: Option<&str>,
) {
    let exact = export_pod_annotations_match((original_digest, original_input), (stored_digest, stored_input));
    assert(!exact == (((original_digest is Some) != (stored_digest is Some)) // checks export_pod_annotations_rule with home_export_pod_identity::check_export_pod_annotations in home_export_job_identity::snapshot_export_manifest_keeps_expected_identity_and_isolation
        || (original_digest is Some && stored_digest is Some && original_digest->Some_0@ != stored_digest->Some_0@)
        || ((original_input is Some) != (stored_input is Some))
        || (original_input is Some && stored_input is Some && original_input->Some_0@ != stored_input->Some_0@)));
    proof { reveal_strlit("digest"); reveal_strlit("{}"); reveal_strlit("{ }"); }
    let good = export_pod_annotations_match((Some("digest"), Some("{}")), (Some("digest"), Some("{}")));
    let changed = export_pod_annotations_match((Some("digest"), Some("{}")), (Some("digest"), Some("{ }")));
    let missing = export_pod_annotations_match((Some("digest"), Some("{}")), (None, Some("{}")));
    assert(good && !changed && !missing);
}

pub fn check_export_pod_checks() {
    proof { reveal_strlit("digest"); reveal_strlit("different"); }
    let annotations = (Some("digest"), None);
    let other_annotations = (Some("different"), None);
    let execution = ExportPodExecution { restart_policy: None, active_deadline_seconds: Some(5),
        termination_grace_period_seconds: None, service_account_name: None, runtime_class_name: None };
    let other_execution = ExportPodExecution { active_deadline_seconds: Some(6), ..execution };
    let isolation = ExportPodIsolation { automount_service_account: Some(false),
        enable_service_links: Some(false), host_network: None, host_pid: None, host_ipc: None,
        share_process_namespace: None, ephemeral_containers: 0, image_pull_secrets: 0 };
    let with_credentials = ExportPodIsolation { automount_service_account: Some(true), ..isolation };
    let wrong_annotations = export_pod_checks_match(annotations, other_annotations, execution, execution, ExportPodIsolation { ..isolation });
    let wrong_execution = export_pod_checks_match(annotations, annotations, execution, other_execution, ExportPodIsolation { ..isolation });
    let credentials = export_pod_checks_match(annotations, annotations, execution, execution, with_credentials);
    let exact = export_pod_checks_match(annotations, annotations, execution, execution, isolation);
    assert(exact && !wrong_annotations && !wrong_execution && !credentials); // checks export_pod_checks_rule with home_export_pod_identity::check_export_pod_checks in home_export_job_identity::snapshot_export_manifest_keeps_expected_identity_and_isolation
}

}
