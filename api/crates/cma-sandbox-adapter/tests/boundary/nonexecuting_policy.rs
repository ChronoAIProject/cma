use cma_sandbox_adapter::nonexecuting_policy::*;

#[test]
fn native_matching_observations_use_the_complete_list() {
    assert!(contains_observation(&[false, false, true], true));
    assert!(contains_observation(&[true, false, true], false));
    assert!(contains_observation(&[false, true, true], false));
    assert!(contains_observation(&[true, true, false], false));
    assert!(!contains_observation(&[true, true, true], false));
    assert!(!contains_observation(&[], true));
}

#[test]
fn native_inspection_uses_the_last_home_and_checks_the_last_mount() {
    use cma_sandbox_adapter::nonexecuting::{validated_runtime_container, InspectionError};
    use k8s_openapi::api::core::v1::Pod;
    use kube::api::DynamicObject;
    use serde_json::json;

    let container = json!({
        "name": "runtime", "image": "fixture",
        "volumeMounts": [
            {"name": "home", "mountPath": "/home/agent"},
            {"name": "scratch", "mountPath": "/scratch"}
        ]
    });
    let member: DynamicObject = serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {"name": "fixture"},
        "spec": {"podTemplate": {"spec": {"containers": [container.clone()]}}}
    }))
    .unwrap();
    let mut pod: Pod = serde_json::from_value(json!({
        "metadata": {"name": "fixture"},
        "spec": {
            "containers": [container],
            "volumes": [
                {"name": "scratch", "emptyDir": {}},
                {"name": "home", "persistentVolumeClaim": {"claimName": "fixture-home"}}
            ]
        },
        "status": {
            "phase": "Running",
            "containerStatuses": [{
                "name": "runtime", "image": "fixture", "imageID": "fixture-id",
                "ready": false, "restartCount": 0
            }]
        }
    }))
    .unwrap();
    assert!(
        validated_runtime_container(&pod, &member, "fixture", "fixture-home")
            .unwrap()
            .is_some()
    );
    pod.spec.as_mut().unwrap().containers[0]
        .volume_mounts
        .as_mut()
        .unwrap()[1]
        .sub_path_expr = Some("unexpected".into());
    assert!(matches!(
        validated_runtime_container(&pod, &member, "fixture", "fixture-home"),
        Err(InspectionError::Rejected(
            "nonexecuting Pod differs from its original runtime or home"
        ))
    ));
}

#[test]
fn native_identifier_allowed() {
    assert!(identifier_allowed(512, false));
    assert!(!identifier_allowed(513, false));
    assert!(!identifier_allowed(0, false));
    assert!(!identifier_allowed(1, true));
}

#[test]
fn native_inspectable_phase() {
    assert!(inspectable_phase(false, Some("Running")));
    assert!(inspectable_phase(false, Some("Failed")));
    assert!(!inspectable_phase(true, Some("Running")));
    assert!(!inspectable_phase(false, Some("Pending")));
}

#[test]
fn native_inspection_mode() {
    assert!(!inspection_mode(Some("Suspended")));
    assert!(inspection_mode(Some("Running")));
    assert!(inspection_mode(None));
}

#[test]
fn native_single_runtime() {
    assert!(single_runtime(1, Some("runtime")));
    assert!(!single_runtime(2, Some("runtime")));
    assert!(!single_runtime(1, Some("other")));
    assert!(!single_runtime(0, None));
}

#[test]
fn native_observed_image_matches() {
    assert!(observed_image_matches(Some("one"), "one"));
    assert!(!observed_image_matches(Some("one"), "two"));
    assert!(!observed_image_matches(None, "one"));
}

#[test]
fn native_home_mount_matches() {
    assert!(home_mount_matches("home", Some(("a", None)), "a"));
    assert!(home_mount_matches("home", Some(("a", Some(false))), "a"));
    assert!(!home_mount_matches("home", Some(("a", Some(true))), "a"));
    assert!(!home_mount_matches("other", Some(("a", None)), "a"));
    assert!(!home_mount_matches("home", Some(("a", None)), "b"));
    assert!(!home_mount_matches("home", None, "a"));
}

#[test]
fn native_stopped_container_allowed() {
    assert!(stopped_container_allowed(false, None, 0));
    assert!(!stopped_container_allowed(false, None, -1));
    assert!(!stopped_container_allowed(false, Some(true), 0));
    assert!(!stopped_container_allowed(true, Some(false), 0));
}

#[test]
fn native_stopped_exit_source() {
    assert!(
        stopped_exit_source(false, Some(Some("CrashLoopBackOff")), false, 1)
            == ExitSource::Previous
    );
    assert!(
        stopped_exit_source(false, Some(Some("CrashLoopBackOff")), false, 0) == ExitSource::None
    );
    assert!(stopped_exit_source(false, None, true, 0) == ExitSource::Current);
    assert!(stopped_exit_source(true, None, true, 0) == ExitSource::None);
    assert!(
        stopped_exit_source(false, Some(Some("CrashLoopBackOff")), true, 1) == ExitSource::None
    );
    assert!(stopped_exit_source(false, Some(None), false, 1) == ExitSource::None);
    assert!(stopped_exit_source(false, Some(Some("Pending")), false, 1) == ExitSource::None);
}

#[test]
fn native_stopped_exit_allowed() {
    assert!(stopped_exit_allowed(
        Some("Error"),
        1,
        None,
        true,
        true,
        false
    ));
    assert!(stopped_exit_allowed(
        Some("Error"),
        1,
        Some(0),
        true,
        true,
        false
    ));
    assert!(!stopped_exit_allowed(
        Some("Error"),
        1,
        None,
        true,
        true,
        true
    ));
    assert!(!stopped_exit_allowed(
        Some("Error"),
        1,
        Some(1),
        true,
        true,
        false
    ));
    assert!(!stopped_exit_allowed(
        Some("Error"),
        0,
        None,
        true,
        true,
        false
    ));
    assert!(!stopped_exit_allowed(
        Some("Error"),
        1,
        None,
        false,
        true,
        false
    ));
    assert!(!stopped_exit_allowed(
        Some("Other"),
        1,
        None,
        true,
        true,
        false
    ));
}

#[test]
fn native_reported_container_matches() {
    assert!(reported_container_matches(None, "a"));
    assert!(reported_container_matches(Some("a"), "a"));
    assert!(!reported_container_matches(Some("b"), "a"));
}

#[test]
fn native_ephemeral_status_allowed() {
    assert!(ephemeral_status_allowed(false, false, None, 0, false));
    assert!(!ephemeral_status_allowed(false, false, None, 0, true));
    assert!(!ephemeral_status_allowed(true, false, None, 0, false));
    assert!(!ephemeral_status_allowed(false, true, None, 0, false));
    assert!(!ephemeral_status_allowed(
        false,
        false,
        Some(true),
        0,
        false
    ));
    assert!(!ephemeral_status_allowed(false, false, None, 1, false));
}

#[test]
fn native_ephemeral_exit_allowed() {
    assert!(ephemeral_exit_allowed(false, false, true, true, true));
    assert!(!ephemeral_exit_allowed(false, false, true, true, false));
    assert!(!ephemeral_exit_allowed(false, false, true, false, true));
    assert!(!ephemeral_exit_allowed(true, false, true, true, true));
    assert!(!ephemeral_exit_allowed(false, true, true, true, true));
    assert!(!ephemeral_exit_allowed(false, false, false, true, true));
}

#[test]
fn native_same_optional_identifier() {
    assert!(same_optional_identifier(Some("a"), Some("a")));
    assert!(!same_optional_identifier(Some("a"), Some("b")));
    assert!(!same_optional_identifier(None, Some("a")));
    assert!(same_optional_identifier(None, None));
}

#[test]
fn native_completed_init_allowed() {
    assert!(completed_init_allowed(false, false, Some((0, true))));
    assert!(!completed_init_allowed(false, false, Some((0, false))));
    assert!(!completed_init_allowed(false, false, Some((1, true))));
    assert!(!completed_init_allowed(false, true, Some((0, true))));
    assert!(!completed_init_allowed(true, false, Some((0, true))));
}

#[test]
fn native_proof_version() {
    assert!(proof_version(true) == 2);
    assert!(proof_version(false) == 1);
}

#[test]
fn native_proof_length_allowed() {
    assert!(proof_length_allowed(4096));
    assert!(!proof_length_allowed(4097));
}

#[test]
fn native_valid_sandbox_generation() {
    assert!(valid_sandbox_generation(1));
    assert!(!valid_sandbox_generation(0));
    assert!(!valid_sandbox_generation(-1));
}

#[test]
fn native_idle_reread_matches() {
    assert!(idle_reread_matches(true, Some("41"), Some("41")));
    assert!(!idle_reread_matches(false, Some("41"), Some("41")));
    assert!(!idle_reread_matches(true, Some("42"), Some("41")));
    assert!(!idle_reread_matches(true, None, Some("41")));
    assert!(idle_reread_matches(true, None, None));
}

#[test]
fn native_suspension_evidence_matches() {
    assert!(suspension_evidence_matches(Some(true)));
    assert!(!suspension_evidence_matches(Some(false)));
    assert!(!suspension_evidence_matches(None));
}

#[test]
fn native_prior_exit_available() {
    assert!(prior_exit_available(false, false, true));
    assert!(!prior_exit_available(true, false, true));
    assert!(!prior_exit_available(false, true, true));
    assert!(!prior_exit_available(false, false, false));
}

#[test]
fn native_timestamps_ordered() {
    assert!(timestamps_ordered(Some(-1), Some(-1)));
    assert!(timestamps_ordered(Some(1000000000), Some(1000000001)));
    assert!(!timestamps_ordered(Some(1000000001), Some(1000000000)));
    assert!(!timestamps_ordered(None, Some(1)));
    assert!(!timestamps_ordered(Some(1), None));
}

#[test]
fn native_same_roster_length() {
    assert!(same_roster_length(0, 0));
    assert!(same_roster_length(2, 2));
    assert!(!same_roster_length(2, 1));
    assert!(!same_roster_length(1, 2));
}

#[test]
fn native_unique_status_index() {
    assert_eq!(unique_status_index(&["two", "one"], "one", true), Some(1));
    assert_eq!(unique_status_index(&["one", "one"], "one", true), None);
    assert_eq!(unique_status_index(&["two"], "one", true), None);
    assert_eq!(unique_status_index(&[""], "", true), None);
    assert_eq!(unique_status_index(&[""], "", false), Some(0));
}

#[test]
fn native_same_text_sequence() {
    let sample = ["one".to_owned(), "two".to_owned()];
    let reordered = ["two".to_owned(), "one".to_owned()];
    assert!(same_text_sequence(&sample, &sample));
    assert!(!same_text_sequence(&sample, &reordered));
    assert!(!same_text_sequence(&[], &sample));
}

#[test]
fn native_same_container_fields() {
    let command = ["/runtime".to_owned()];
    let args = ["--serve".to_owned()];
    let other_args = ["--inspect".to_owned()];
    let container = |args| ContainerFields {
        name: "runtime",
        image: Some("original"),
        command: &command,
        args,
    };
    assert!(same_container_fields(
        container(&args),
        container(&args),
        true,
        true
    ));
    assert!(!same_container_fields(
        container(&args),
        container(&other_args),
        true,
        true
    ));
    assert!(!same_container_fields(
        container(&args),
        container(&args),
        false,
        true
    ));
    assert!(!same_container_fields(
        container(&args),
        container(&args),
        true,
        false
    ));
}

#[test]
fn native_same_mount_fields() {
    let mount = |sub_path_expr| MountFields {
        name: "home",
        path: "/home",
        read_only: false,
        sub_path: "",
        sub_path_expr,
        propagation: None,
        recursive_read_only: None,
    };
    assert!(same_mount_fields(mount(""), mount("")));
    assert!(!same_mount_fields(mount(""), mount("sub")));
}
