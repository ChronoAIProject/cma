use cma_runtime_wire::runtime_status::RuntimeStatusRequest;
use cma_sandbox_adapter::{
    model_pod_binding::PodBinding, receiver_incarnation::observe_receiver_incarnation,
};
use cma_sandbox_contract::runtime_startup_policy::{
    RetainedStartupPolicyExpectation, RetainedStartupPolicyReadback,
};
use k8s_openapi::api::core::v1::Pod;
use kube::api::DynamicObject;
use serde_json::{json, Value};

fn binding() -> PodBinding {
    PodBinding {
        sandbox_name: "member".to_owned(),
        sandbox_uid: "member-uid".to_owned(),
        pod_name: "member".to_owned(),
        pod_uid: "pod-uid".to_owned(),
        pod_ip: "192.0.2.20".parse().unwrap(),
        runtime_generation: Some(7),
        runtime_container_id: Some("container".to_owned()),
        runtime_restart_count: Some(0),
    }
}

fn sandbox(generation: Option<&str>) -> DynamicObject {
    let mut value = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "metadata": {"name": "member", "uid": "member-uid", "generation": 11,
            "annotations": {"cma/runtime-contract": "4"}},
    });
    if let Some(generation) = generation {
        value["metadata"]["annotations"]["cma/runtime-generation"] = json!(generation);
    }
    serde_json::from_value(value).unwrap()
}

fn pod() -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": "member", "uid": "pod-uid"},
        "spec": {"containers": [{"name": "runtime", "image": "fixture"}]},
        "status": {"containerStatuses": [{"name": "runtime", "ready": true,
            "image": "fixture", "imageID": "docker-pullable://fixture@sha256:image",
            "containerID": "container", "restartCount": 0,
            "state": {"running": {"startedAt": "2026-12-31T20:00:00Z"}}}]},
    })
}

#[test]
fn only_the_exact_owned_runtime_can_supply_a_receiver() {
    let expected = binding();
    let member = sandbox(Some("7"));
    let valid: Pod = serde_json::from_value(pod()).unwrap();
    let identity = observe_receiver_incarnation(&member, &valid, &expected, &expected).unwrap();
    assert_eq!(identity.image_id, "docker-pullable://fixture@sha256:image");
    assert_eq!(identity.runtime_contract.as_deref(), Some("4"));

    let mut changed_binding = expected.clone();
    changed_binding.pod_uid = "replaced".to_owned();
    assert!(matches!(
        observe_receiver_incarnation(&member, &valid, &changed_binding, &expected),
        Err("runtime receiver incarnation changed")
    ));
    for (id, count) in [
        (None, Some(0)),
        (Some(""), Some(0)),
        (Some("container"), None),
        (Some("container"), Some(-1)),
    ] {
        let incomplete = PodBinding {
            runtime_container_id: id.map(str::to_owned),
            runtime_restart_count: count,
            ..expected.clone()
        };
        assert!(matches!(
            observe_receiver_incarnation(&member, &valid, &incomplete, &incomplete),
            Err("runtime receiver incarnation is incomplete")
        ));
    }

    let status = pod()["status"]["containerStatuses"][0].clone();
    for (path, value) in [
        ("/spec", Value::Null),
        ("/status", Value::Null),
        ("/spec/containers", json!([])),
        (
            "/spec/containers",
            json!([{"name":"runtime"},{"name":"sidecar"}]),
        ),
        ("/spec/containers/0/name", json!("foreign")),
        ("/spec/hostNetwork", json!(true)),
        ("/spec/ephemeralContainers", json!([{"name":"debug"}])),
        (
            "/spec/initContainers",
            json!([{"name":"setup","restartPolicy":"Always"}]),
        ),
        (
            "/status/ephemeralContainerStatuses",
            json!([status.clone()]),
        ),
        ("/status/containerStatuses", json!([status.clone(), status])),
        ("/status/containerStatuses/0/name", json!("foreign")),
        ("/status/containerStatuses/0/ready", json!(false)),
        ("/status/containerStatuses/0/containerID", json!("replaced")),
        ("/status/containerStatuses/0/imageID", json!("")),
        ("/status/containerStatuses/0/state", json!({"running":{}})),
    ] {
        let mut changed = pod();
        changed
            .pointer_mut(path)
            .map(|slot| *slot = value.clone())
            .unwrap_or_else(|| {
                let (parent, key) = path.rsplit_once('/').unwrap();
                changed.pointer_mut(parent).unwrap()[key] = value;
            });
        let changed = serde_json::from_value(changed).unwrap();
        assert!(
            matches!(
                observe_receiver_incarnation(&member, &changed, &expected, &expected),
                Err("runtime receiver incarnation is incomplete")
            ),
            "{path}"
        );
    }
}

#[test]
fn retained_startup_policy_checks_generation_and_image() {
    let expected = binding();
    let live = serde_json::from_value(pod()).unwrap();
    let runtime = RuntimeStatusRequest {
        sandbox_id: "sandbox".to_owned(),
        generation: 7,
        home_identity: "home".to_owned(),
    };
    let readback = RetainedStartupPolicyReadback {
        runtime: &runtime,
        boot_id: "boot",
        image: "fixture@sha256:image",
        config_digest: "sha256:config",
        expectation: RetainedStartupPolicyExpectation::Contract4,
    };
    for (generation, matches) in [(Some("7"), true), (Some("6"), false), (None, false)] {
        let identity =
            observe_receiver_incarnation(&sandbox(generation), &live, &expected, &expected)
                .unwrap();
        assert_eq!(identity.matches_retained_startup_policy(&readback), matches);
        let other = RetainedStartupPolicyReadback {
            image: "fixture@sha256:other",
            ..readback
        };
        assert!(!identity.matches_retained_startup_policy(&other));
    }
    for generation in ["0", "", "invalid", "18446744073709551616"] {
        assert!(matches!(
            observe_receiver_incarnation(&sandbox(Some(generation)), &live, &expected, &expected),
            Err("runtime receiver incarnation is incomplete")
        ));
    }
}
