use super::*;

#[test]
fn legacy_probe_compatibility_continues_to_check_the_provider_fingerprint() {
    let request = super::super::tests::request();
    let config = super::super::tests::config();
    let desired = desired(&config, &request, "fixture-control").unwrap();
    let mut prior = desired.clone();
    prior.data["spec"]["podTemplate"]["spec"]["containers"][0]["readinessProbe"]["periodSeconds"] =
        json!(2);
    let digest = spec_digest(&prior.data["spec"]).unwrap();
    prior.annotations_mut().insert(SPEC_ANNOTATION.into(), digest);
    assert!(spec_annotation_matches(&prior, &desired).unwrap());
    prior.data["spec"]["podTemplate"]["spec"]["containers"][0]["name"] = json!("other");
    let digest = spec_digest(&prior.data["spec"]).unwrap();
    prior.annotations_mut().insert(SPEC_ANNOTATION.into(), digest);
    assert!(!spec_annotation_matches(&prior, &desired).unwrap());
}

#[test]
fn native_allocation_key_does_not_change_provider_spec_fingerprint() {
    let deployment = crate::hosted::HostedDeployment::default();
    let mut admitted = direct_native_provision_request();
    let mut keyed = deployment.render_request(&admitted).unwrap();
    admitted.native_allocation_key = None;
    let historical = deployment.render_request(&admitted).unwrap();
    let fingerprint = keyed.metadata.remove("cma/spec-sha256").unwrap();

    assert_eq!(historical.metadata["cma/spec-sha256"], fingerprint);
    assert_eq!(
        crate::hosted::provider_request_fingerprint(&keyed).unwrap(),
        fingerprint,
    );
}

#[test]
fn logical_native_key_preserves_the_provider_name_and_binds_the_sandbox() {
    let mut request = super::super::tests::request();
    request
        .metadata
        .insert("cma/sandbox".into(), "sbx_one".into());
    let config = super::super::tests::config();
    let original = desired(&config, &request, "fixture-control").unwrap();

    let key = ProviderSandboxRequest::NATIVE_ALLOCATION_KEY;
    request.metadata.insert(key.into(), "sbx-sbx_one".into());
    let keyed = desired(&config, &request, "fixture-control").unwrap();
    assert!(dns_label(&keyed.name_any()));
    assert_eq!(original.name_any(), keyed.name_any());
    assert_eq!(original.annotations(), keyed.annotations());

    request.metadata.insert(key.into(), "sbx-sbx_other".into());
    assert!(name(&request).is_err());
    assert!(desired_at(&config, &request, "fixture-control", &original.name_any()).is_err());
}

#[test]
fn pod_started_binding_accepts_running_runtime_without_ready_condition_and_rejects_unstarted() {
    let sandbox: DynamicObject = serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {
            "name": "warm-member",
            "namespace": "cma-test",
            "uid": "sandbox-uid",
            "annotations": { "cma/runtime-generation": "2" }
        },
        "spec": { "operatingMode": "Running" }
    }))
    .unwrap();
    let started_pod = || {
        json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": {
                "name": "warm-member",
                "namespace": "cma-test",
                "uid": "pod-uid"
            },
            "status": {
                "phase": "Running",
                "podIP": "10.0.0.9",
                "conditions": [{ "type": "Ready", "status": "False" }],
                "containerStatuses": [{
                    "name": "runtime",
                    "ready": false,
                    "restartCount": 0,
                    "containerID": "containerd://started",
                    "state": { "running": { "startedAt": "2026-12-07T00:00:00Z" } }
                }]
            }
        })
    };
    let pod: Pod = serde_json::from_value(started_pod()).unwrap();
    // Strict pod_binding still requires Ready=True.
    assert!(matches!(
        pod_binding(&sandbox, &pod),
        Err(crate::AdapterError::Unavailable(_))
    ));
    let binding = pod_started_binding(&sandbox, &pod).unwrap();
    assert_eq!(binding.sandbox_uid, "sandbox-uid");
    assert_eq!(binding.pod_uid, "pod-uid");
    assert_eq!(
        binding.pod_ip,
        "10.0.0.9".parse::<std::net::IpAddr>().unwrap()
    );
    assert_eq!(binding.runtime_generation, Some(2));
    assert_eq!(
        binding.runtime_container_id.as_deref(),
        Some("containerd://started")
    );
    assert_eq!(binding.runtime_restart_count, Some(0));

    for case in [
        "pending",
        "deleting",
        "no_ip",
        "loopback_ip",
        "empty_container_id",
        "waiting",
        "terminated",
    ] {
        let mut value = started_pod();
        match case {
            "pending" => {
                value["status"]["phase"] = json!("Pending");
                value["status"].as_object_mut().unwrap().remove("podIP");
            }
            "deleting" => value["metadata"]["deletionTimestamp"] = json!("2026-12-07T00:00:01Z"),
            "no_ip" => {
                value["status"].as_object_mut().unwrap().remove("podIP");
            }
            "loopback_ip" => value["status"]["podIP"] = json!("127.0.0.1"),
            "empty_container_id" => {
                value["status"]["containerStatuses"][0]["containerID"] = json!("")
            }
            "waiting" => {
                value["status"]["containerStatuses"][0]["state"] =
                    json!({ "waiting": { "reason": "ContainerCreating" } });
            }
            "terminated" => {
                value["status"]["containerStatuses"][0]["state"] =
                    json!({ "terminated": { "exitCode": 1 } });
            }
            _ => unreachable!(),
        }
        let pod: Pod = serde_json::from_value(value).unwrap();
        let result = pod_started_binding(&sandbox, &pod);
        if case == "loopback_ip" {
            assert!(
                matches!(result, Err(crate::AdapterError::Rejected(_))),
                "{case}: {result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(crate::AdapterError::Unavailable(_))),
                "{case}: {result:?}"
            );
        }
    }
}
