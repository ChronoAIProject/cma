use cma_sandbox_adapter::{
    model_pod_binding::{
        is_resumed_native_vct_running, pod_binding, pod_started_binding, retirement_pod_binding,
        runtime_pod_binding,
    },
    pod_binding_policy::PodBindingError::{Rejected, Unavailable},
    NATIVE_HOME_ANNOTATION,
};
use k8s_openapi::api::core::v1::Pod;
use kube::api::DynamicObject;
use serde_json::{json, Value};

fn member() -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "name": "member",
            "uid": "member-uid",
            "annotations": {"cma/runtime-generation": "2", (NATIVE_HOME_ANNOTATION): "home-proof"}
        },
        "spec": {"operatingMode": "Running"}
    }))
    .unwrap()
}

fn observed() -> Value {
    json!({
        "metadata": {"name": "owned-pod", "uid": "pod-uid"},
        "status": {
            "phase": "Running",
            "podIP": "10.0.0.8",
            "conditions": [{"type": "Ready", "status": "True"}],
            "containerStatuses": [{
                "name": "runtime", "image": "runtime", "imageID": "fixture",
                "ready": true, "restartCount": 2, "containerID": "containerd://first",
                "state": {"running": {}}
            }]
        }
    })
}

fn pod(value: Value) -> Pod {
    serde_json::from_value(value).unwrap()
}

#[test]
fn pod_binding_checks_readiness_identity_and_address() {
    let object = member();
    let mut value = observed();
    let mut second = value["status"]["containerStatuses"][0].clone();
    second["containerID"] = json!("containerd://second");
    value["status"]["containerStatuses"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let binding = pod_binding(&object, &pod(value)).unwrap();
    assert_eq!(binding.sandbox_uid, "member-uid");
    assert_eq!(binding.pod_uid, "pod-uid");
    assert_eq!(binding.runtime_generation, Some(2));
    assert_eq!(
        binding.runtime_container_id.as_deref(),
        Some("containerd://first")
    );
    assert_eq!(binding.runtime_restart_count, Some(2));

    for address in [
        "127.0.0.1",
        "0.0.0.0",
        "169.254.1.1",
        "224.0.0.1",
        "::1",
        "::",
        "ff02::1",
        "fe80::1",
    ] {
        let mut value = observed();
        value["status"]["podIP"] = json!(address);
        assert_eq!(
            pod_binding(&object, &pod(value)),
            Err(Rejected("Pod address is not routable"))
        );
    }
    let mut value = observed();
    value["status"]["podIP"] = json!("invalid");
    assert_eq!(
        pod_binding(&object, &pod(value)),
        Err(Unavailable("Pod has no valid IP"))
    );

    let mut value = observed();
    value["status"]["conditions"][0]["type"] = json!("ContainersReady");
    assert_eq!(
        pod_binding(&object, &pod(value)),
        Err(Unavailable("Pod is not ready"))
    );
    let mut value = observed();
    value["metadata"]["uid"] = json!("");
    let no_uid = pod(value);
    assert_eq!(
        pod_binding(&object, &no_uid),
        Err(Rejected("Pod UID missing"))
    );
    let mut missing = object.clone();
    missing.metadata.uid = None;
    assert_eq!(
        pod_binding(&missing, &no_uid),
        Err(Rejected("Sandbox UID missing"))
    );
    missing.metadata.uid = Some(String::new());
    assert_eq!(
        pod_binding(&missing, &pod(observed())).unwrap().sandbox_uid,
        ""
    );
}

#[test]
fn pod_binding_requires_exact_started_incarnation() {
    let object = member();
    let mut value = observed();
    value["status"]["conditions"] = json!([]);
    assert!(pod_started_binding(&object, &pod(value.clone())).is_ok());
    assert!(matches!(
        pod_binding(&object, &pod(value.clone())),
        Err(Unavailable(_))
    ));
    for (field, data) in [
        ("restartCount", json!(-1)),
        ("containerID", json!("")),
        ("containerID", Value::Null),
        ("name", json!("foreign")),
        ("state", json!({"waiting": {}})),
        ("state", json!({"running": {}, "waiting": {}})),
        (
            "state",
            json!({"running": {}, "terminated": {"exitCode": 0}}),
        ),
    ] {
        let mut broken = value.clone();
        broken["status"]["containerStatuses"][0][field] = data;
        assert_eq!(
            pod_started_binding(&object, &pod(broken)),
            Err(Unavailable("Pod runtime container is not started"))
        );
    }
    value["status"]["phase"] = json!("Pending");
    assert_eq!(
        pod_started_binding(&object, &pod(value)),
        Err(Unavailable("Pod is not started"))
    );
}

#[test]
fn pod_binding_requires_stored_resume_authority() {
    let object = member();
    let mut observed = observed();
    observed["status"]["conditions"] = json!([]);
    let started = pod(observed.clone());
    assert!(runtime_pod_binding(
        &object,
        &started,
        |raw, generation| raw == "home-proof" && generation == 2,
        |_| panic!("a started binding needs no Ready fallback"),
    )
    .is_ok());
    assert_eq!(
        runtime_pod_binding(&object, &started, |_, _| false, |_| panic!()),
        Err(Unavailable("Pod is not ready"))
    );
    for generation in [None, Some("not-decimal"), Some("-1")] {
        let mut bad = object.clone();
        let annotations = bad.metadata.annotations.as_mut().unwrap();
        annotations.remove("cma/runtime-generation");
        if let Some(version) = generation {
            annotations.insert("cma/runtime-generation".into(), version.into());
        }
        assert!(!is_resumed_native_vct_running(&bad, |_, _| panic!()));
    }
    observed["status"]["conditions"] = json!([{"type":"Ready", "status":"True"}]);
    observed["status"]["containerStatuses"][0]["containerID"] = json!("");
    let ready = pod(observed.clone());
    assert_eq!(
        runtime_pod_binding(&object, &ready, |_, _| true, |_| false),
        Err(Unavailable("Pod runtime container is not started"))
    );
    assert_eq!(
        runtime_pod_binding(&object, &ready, |_, _| true, |_| true),
        pod_binding(&object, &ready)
    );
    observed["status"]["podIP"] = json!("::1");
    assert_eq!(
        runtime_pod_binding(&object, &pod(observed), |_, _| true, |_| panic!()),
        Err(Rejected("Pod address is not routable"))
    );
}

#[test]
fn retiring_pod_binding_preserves_incomplete_and_terminal_results() {
    let object = member();
    assert_eq!(
        retirement_pod_binding(&object, &Pod::default()),
        Err(Unavailable("Pod status missing"))
    );
    let mut value = observed();
    assert_eq!(
        retirement_pod_binding(&object, &pod(value.clone())),
        pod_binding(&object, &pod(value.clone())).map(Some)
    );
    for phase in ["Succeeded", "Failed", "Unknown"] {
        value["status"]["phase"] = json!(phase);
        assert_eq!(
            retirement_pod_binding(&object, &pod(value.clone())),
            Err(Unavailable("retirement Pod phase is unknown"))
        );
    }
    value["status"]["phase"] = json!("Pending");
    assert_eq!(
        retirement_pod_binding(&object, &pod(value.clone())),
        Ok(None)
    );
    value["metadata"]["deletionTimestamp"] = json!("2026-12-31T00:00:00Z");
    assert_eq!(
        retirement_pod_binding(&object, &pod(value)),
        Err(Unavailable("retirement Pod is being replaced or deleted"))
    );
    let mut incomplete = observed();
    incomplete["status"]["conditions"] = json!([]);
    assert_eq!(retirement_pod_binding(&object, &pod(incomplete)), Ok(None));
    let mut crash = observed();
    crash["status"]["containerStatuses"][0]["state"] =
        json!({"waiting": {"reason": "CrashLoopBackOff"}});
    assert_eq!(
        retirement_pod_binding(&object, &pod(crash.clone())),
        Ok(None)
    );
    crash["status"]["containerStatuses"][0]["name"] = json!("sidecar");
    assert!(retirement_pod_binding(&object, &pod(crash))
        .unwrap()
        .is_some());
    let mut address = observed();
    address["status"]["podIP"] = json!("");
    assert_eq!(
        retirement_pod_binding(&object, &pod(address.clone())),
        Ok(None)
    );
    address["status"]["podIP"] = json!("169.254.1.8");
    assert_eq!(
        retirement_pod_binding(&object, &pod(address)),
        Err(Rejected("Pod address is not routable"))
    );
}
