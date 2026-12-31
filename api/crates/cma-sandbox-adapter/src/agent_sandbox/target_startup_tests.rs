use super::*;
use k8s_openapi::api::core::v1::Pod;
use kube::api::DynamicObject;
use serde_json::json;

fn target_image() -> String {
    format!("localhost:5000/cma-runtime@sha256:{}", "b".repeat(64))
}

fn other_image() -> String {
    format!("localhost:5000/cma-runtime@sha256:{}", "c".repeat(64))
}

fn expectation() -> TargetStartupExpectation {
    TargetStartupExpectation {
        sandbox_uid: "sbx-uid-1".into(),
        generation: 6,
        target_image: target_image(),
    }
}

fn sandbox_object(image: &str, generation: u64, mode: &str) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "name": "cma-claim-target",
            "namespace": "cma-ns",
            "uid": "sbx-uid-1",
            "resourceVersion": "42",
            "annotations": {
                "cma/runtime-generation": generation.to_string(),
                "cma/image-sha256": image_sha256(image),
            }
        },
        "spec": {
            "operatingMode": mode,
            "podTemplate": {
                "spec": {
                    "containers": [
                        {"name": "runtime", "image": image}
                    ]
                }
            }
        }
    }))
    .unwrap()
}

fn pod_with_status(spec_image: &str, container_statuses: serde_json::Value) -> Pod {
    serde_json::from_value(json!({
        "apiVersion": "v1",
        "kind": "Pod",
        "metadata": {
            "name": "cma-claim-target-pod",
            "namespace": "cma-ns",
            "uid": "pod-uid-6"
        },
        "spec": {
            "containers": [
                {"name": "runtime", "image": spec_image}
            ]
        },
        "status": {
            "phase": "Running",
            "containerStatuses": container_statuses
        }
    }))
    .unwrap()
}

#[test]
fn detects_first_terminated_exit_and_crashloop_last_state_for_exact_target() {
    let image = target_image();
    let expected = expectation();
    let object = sandbox_object(&image, 6, "Running");
    let container_id = format!("containerd://{}", "a".repeat(64));

    let immediate = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": image,
            "imageID": image,
            "ready": false,
            "restartCount": 0,
            "containerID": container_id,
            "state": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 2,
                    "reason": "Error",
                    "startedAt": "2026-12-06T12:55:00Z",
                    "finishedAt": "2026-12-06T12:55:04Z"
                }
            }
        }]),
    );
    let observed = nonzero_startup_exit(&object, &immediate, &expected)
        .expect("exact first exit must trigger immediate refusal");
    assert_eq!(observed.sandbox_uid, "sbx-uid-1");
    assert_eq!(observed.pod_uid, "pod-uid-6");
    assert_eq!(observed.generation, 6);
    assert_eq!(observed.target_image, image);
    assert_eq!(observed.container_id, container_id);
    assert_eq!(observed.exit_code, 2);
    assert_eq!(observed.reason.as_deref(), Some("Error"));

    let crashloop = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": image,
            "imageID": format!("docker-pullable://{image}"),
            "ready": false,
            "restartCount": 1,
            "state": {
                "waiting": {"reason": "CrashLoopBackOff"}
            },
            "lastState": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 2,
                    "reason": "Error",
                    "startedAt": "2026-12-06T12:55:00Z",
                    "finishedAt": "2026-12-06T12:55:04Z"
                }
            }
        }]),
    );
    let observed = nonzero_startup_exit(&object, &crashloop, &expected)
        .expect("CrashLoopBackOff with lastState exit 2 must trigger refusal");
    assert_eq!(observed.exit_code, 2);
    assert_eq!(observed.container_id, container_id);

    // Containerd reports the OCI image config digest in containerStatuses[].image
    // while containerStatuses[].imageID carries the pulled manifest repo digest.
    let containerd_config_image = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": format!("sha256:{}", "d".repeat(64)),
            "imageID": image,
            "ready": false,
            "restartCount": 1,
            "state": {
                "waiting": {"reason": "CrashLoopBackOff"}
            },
            "lastState": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 2,
                    "reason": "Error",
                    "startedAt": "2026-12-06T12:55:00Z",
                    "finishedAt": "2026-12-06T12:55:04Z"
                }
            }
        }]),
    );
    let observed = nonzero_startup_exit(&object, &containerd_config_image, &expected)
        .expect("containerd config digest in status.image must match via spec.image and imageID");
    assert_eq!(observed.exit_code, 2);
    assert_eq!(observed.container_id, container_id);
}

#[test]
fn rejects_stale_disjoint_sidecar_pending_or_ambiguous_evidence() {
    let image = target_image();
    let other = other_image();
    let expected = expectation();
    let object = sandbox_object(&image, 6, "Running");
    let container_id = format!("containerd://{}", "a".repeat(64));

    let valid_status = |status_image: &str, image_id: &str, exit_code: i32| {
        json!([{
            "name": "runtime",
            "image": status_image,
            "imageID": image_id,
            "ready": false,
            "restartCount": 1,
            "state": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": exit_code,
                    "reason": "Error",
                    "finishedAt": "2026-12-06T12:55:04Z"
                }
            }
        }])
    };

    let valid_pod = pod_with_status(&image, valid_status(&image, &image, 2));

    // Wrong Sandbox UID, wrong generation, Suspended mode, or deleting Sandbox.
    let mut wrong_uid = object.clone();
    wrong_uid.metadata.uid = Some("sbx-uid-other".into());
    assert!(nonzero_startup_exit(&wrong_uid, &valid_pod, &expected).is_none());
    let mut wrong_template = object.clone();
    *wrong_template
        .data
        .pointer_mut("/spec/podTemplate/spec/containers")
        .unwrap() = json!([
        {"name": "sidecar", "image": image},
        {"name": "runtime", "image": other},
    ]);
    assert!(nonzero_startup_exit(&wrong_template, &valid_pod, &expected).is_none());
    assert!(
        nonzero_startup_exit(&sandbox_object(&image, 5, "Running"), &valid_pod, &expected)
            .is_none()
    );
    assert!(nonzero_startup_exit(
        &sandbox_object(&image, 6, "Suspended"),
        &valid_pod,
        &expected
    )
    .is_none());
    assert!(
        nonzero_startup_exit(&sandbox_object(&other, 6, "Running"), &valid_pod, &expected)
            .is_none()
    );

    // Deleting Pod, old Pod image, mismatched status imageID, or exit code 0.
    let mut deleting_pod = valid_pod.clone();
    deleting_pod.metadata.deletion_timestamp =
        Some(serde_json::from_value(json!("2026-12-06T12:55:05Z")).expect("deletion timestamp"));
    assert!(nonzero_startup_exit(&object, &deleting_pod, &expected).is_none());
    let mut empty_uid_pod = valid_pod.clone();
    empty_uid_pod.metadata.uid = Some(String::new());
    assert!(nonzero_startup_exit(&object, &empty_uid_pod, &expected).is_none());
    assert!(nonzero_startup_exit(
        &object,
        &pod_with_status(&other, valid_status(&image, &image, 2)),
        &expected
    )
    .is_none());
    assert!(nonzero_startup_exit(
        &object,
        &pod_with_status(&image, valid_status(&image, &other, 2)),
        &expected
    )
    .is_none());
    assert!(nonzero_startup_exit(
        &object,
        &pod_with_status(&image, valid_status(&image, "", 2)),
        &expected
    )
    .is_none());
    assert!(nonzero_startup_exit(
        &object,
        &pod_with_status(&image, valid_status(&image, &image, 0)),
        &expected
    )
    .is_none());

    // Sidecar exit 2 while runtime container is still Pending stays retryable.
    let sidecar_exit = pod_with_status(
        &image,
        json!([
            {
                "name": "sidecar",
                "image": image,
                "imageID": image,
                "ready": false,
                "restartCount": 1,
                "state": {
                    "terminated": {
                        "containerID": container_id,
                        "exitCode": 2,
                        "finishedAt": "2026-12-06T12:55:04Z"
                    }
                }
            },
            {
                "name": "runtime",
                "image": image,
                "imageID": "",
                "ready": false,
                "restartCount": 0,
                "state": {"waiting": {"reason": "ContainerCreating"}}
            }
        ]),
    );
    assert!(nonzero_startup_exit(&object, &sidecar_exit, &expected).is_none());

    // Mismatched containerID between current status and terminated state stays retryable.
    let mismatched_incarnation = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": image,
            "imageID": image,
            "ready": false,
            "restartCount": 1,
            "containerID": format!("containerd://{}", "f".repeat(64)),
            "state": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 2,
                    "finishedAt": "2026-12-06T12:55:04Z"
                }
            },
            "lastState": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 3,
                    "finishedAt": "2026-12-06T12:54:04Z"
                }
            }
        }]),
    );
    assert!(nonzero_startup_exit(&object, &mismatched_incarnation, &expected).is_none());

    // Missing finishedAt stays retryable.
    let missing_finished = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": image,
            "imageID": image,
            "ready": false,
            "restartCount": 0,
            "state": {
                "terminated": {
                    "containerID": container_id,
                    "exitCode": 2
                }
            }
        }]),
    );
    assert!(nonzero_startup_exit(&object, &missing_finished, &expected).is_none());
}

#[test]
fn target_startup_keeps_the_first_runtime_entry() {
    let image = target_image();
    let stale = other_image();
    let status = |name: &str, image_id: &str| {
        json!({
            "name": name,
            "image": image,
            "imageID": image_id,
            "ready": false,
            "restartCount": 0
        })
    };

    let mut pod = pod_with_status(
        &image,
        json!([
            status("sidecar", &image),
            status("runtime", &stale),
            status("runtime", &image)
        ]),
    );
    assert!(runtime_for_image(&pod, &image).is_none());
    pod.status
        .as_mut()
        .unwrap()
        .container_statuses
        .as_mut()
        .unwrap()
        .swap(1, 2);
    assert_eq!(runtime_for_image(&pod, &image).unwrap().image_id, image);

    let containers = &mut pod.spec.as_mut().unwrap().containers;
    containers.insert(
        0,
        k8s_openapi::api::core::v1::Container {
            name: "runtime".into(),
            image: Some(stale),
            ..Default::default()
        },
    );
    assert!(runtime_for_image(&pod, &image).is_none());
}

#[test]
fn target_startup_does_not_report_a_ready_runtime_exit() {
    let image = target_image();
    let object = sandbox_object(&image, 6, "Running");
    let mut pod = pod_with_status(
        &image,
        json!([{
            "name": "runtime",
            "image": image,
            "imageID": image,
            "ready": true,
            "restartCount": 0,
            "state": {"terminated": {
                "containerID": "containerd://fixture",
                "exitCode": 3,
                "finishedAt": "2026-12-06T12:55:04Z"
            }}
        }]),
    );
    let expected = expectation();
    assert!(nonzero_startup_exit(&object, &pod, &expected).is_none());
    pod.status
        .as_mut()
        .unwrap()
        .container_statuses
        .as_mut()
        .unwrap()[0]
        .ready = false;
    assert_eq!(
        nonzero_startup_exit(&object, &pod, &expected)
            .unwrap()
            .exit_code,
        3
    );
}
