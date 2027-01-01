use super::*;

#[test]
fn invalid_resume_origin_never_supplies_authority() {
    for invalid in ["", "{}", "null", "[]", r#"{"claim":null}"#] {
        assert!(!validates_resume(invalid, 2));
    }
}

#[test]
fn binding_error_preserves_the_two_original_categories() {
    assert!(matches!(
        binding_error(PodBindingError::Rejected("fixture rejected")),
        crate::AdapterError::Rejected(detail) if detail == "fixture rejected"
    ));
    assert!(matches!(
        binding_error(PodBindingError::Unavailable("fixture pending")),
        crate::AdapterError::Unavailable(detail) if detail == "fixture pending"
    ));
}

#[test]
fn native_resource_preserves_the_original_quantity_range_and_text() {
    let mut request = super::super::tests::request();
    for (value, expected) in [
        ("1m", true), ("0002m", true), ("1048576m", true), ("1048577m", false),
        ("0m", false), ("1Mi", false), ("not-a-numberm", false),
    ] {
        request.resource_limits.insert("cpu".into(), value.into());
        if expected {
            assert_eq!(resource(&request, "cpu", "m").unwrap(), value);
        } else {
            assert!(matches!(
                resource(&request, "cpu", "m"),
                Err(crate::AdapterError::Rejected(detail)) if detail == "invalid resource size"
            ));
        }
    }
    request.resource_limits.remove("cpu");
    assert!(matches!(
        resource(&request, "cpu", "m"),
        Err(crate::AdapterError::Rejected(detail)) if detail == "CPU and memory are required"
    ));
}

#[test]
fn native_sandbox_rendering_checks_original_request_authority() {
    let config = super::super::tests::config();
    let template = super::super::tests::request();
    let name = name(&template).unwrap();
    assert!(desired_at(&config, &template, "fixture-control", &name).is_ok());
    for invalid in ["owner", "command", "timeout", "control"] {
        let mut request = template.clone();
        match invalid {
            "owner" => { request.metadata.insert(OWNER_LABEL.into(), "other".into()); }
            "command" => request.entrypoint.clear(),
            "timeout" => request.timeout = Some(1),
            "control" => { request.env.insert("CHRONO_RUNTIME_CONTROL_TOKEN".into(), "other".into()); }
            _ => unreachable!(),
        }
        assert!(matches!(
            desired_at(&config, &request, "fixture-control", &name),
            Err(crate::AdapterError::Rejected(detail))
                if detail == "Sandbox request has invalid ownership, command or lifecycle configuration"
        ), "{invalid}");
    }
}

#[test]
fn deployment_admission_checks_each_original_field() {
    let original = super::super::tests::config();
    for (namespace, deployment, account, class, secrets, key, allowed) in [
        ("ns", "Team.A_B-2", "sa", None, vec![], "é".repeat(16), true),
        ("ns", "Team2", "sa", Some("runtime"), vec!["a", "b"], "a".repeat(8192), true),
        ("Ns", "Team2", "sa", None, vec![], "a".repeat(32), false),
        ("ns", "Team2.", "sa", None, vec![], "a".repeat(32), false),
        ("ns", "Téam2", "sa", None, vec![], "a".repeat(32), false),
        ("ns", "Team2", "sa_", None, vec![], "a".repeat(32), false),
        ("ns", "Team2", "sa", Some(""), vec![], "a".repeat(32), false),
        ("ns", "Team2", "sa", None, vec!["valid", "Invalid"], "a".repeat(32), false),
        ("ns", "Team2", "sa", None, vec!["Invalid", "valid"], "a".repeat(32), false),
        ("ns", "Team2", "sa", None, vec![], format!("{}a", "é".repeat(15)), false),
        ("ns", "Team2", "sa", None, vec![], "a".repeat(8193), false),
    ] {
        let config = AgentSandboxConfig {
            namespace: namespace.into(),
            deployment: deployment.into(),
            service_account: account.into(),
            runtime_class: class.map(str::to_owned),
            image_pull_secrets: secrets.into_iter().map(str::to_owned).collect(),
            control_key: key,
            ..original.clone()
        };
        if allowed {
            assert!(config.validate().is_ok());
        } else {
            assert!(matches!(
                config.validate(),
                Err(crate::AdapterError::Rejected(detail))
                    if detail == "invalid agent-sandbox deployment configuration"
            ));
        }
    }
}

#[test]
fn native_handle_requires_the_original_name_and_uid() {
    let observed: DynamicObject = serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": { "name": "member-one", "uid": "uid-7" }
    }))
    .unwrap();
    let runtime = handle(&observed).unwrap();
    assert_eq!(runtime.0, "agent-sandbox:member-one:uid-7");
    assert_eq!(parse_handle(&runtime).unwrap(), ("member-one", "uid-7"));
    let mut absent = observed.clone();
    absent.metadata.uid = None;
    assert!(matches!(
        handle(&absent),
        Err(crate::AdapterError::Rejected(detail)) if detail == "Sandbox UID missing"
    ));
    for (encoded, expected) in [
        ("other:member:uid", "invalid agent-sandbox runtime handle"),
        ("agent-sandbox:member", "invalid agent-sandbox runtime handle"),
        ("agent-sandbox:Member:uid", "invalid Sandbox name or UID"),
        ("agent-sandbox:member:uid-", "invalid Sandbox name or UID"),
        ("agent-sandbox::uid", "invalid Sandbox name or UID"),
        ("agent-sandbox:member:", "invalid Sandbox name or UID"),
        ("agent-sandbox:member:uid:extra", "invalid Sandbox name or UID"),
    ] {
        assert!(matches!(
            parse_handle(&RuntimeHandle(encoded.into())),
            Err(crate::AdapterError::Rejected(detail)) if detail == expected
        ));
    }
}

#[test]
fn native_member_alias_preserves_prefix_and_parse_refusals() {
    assert_eq!(native_member_identity(&RuntimeHandle("remote".into())).unwrap(), None);
    assert_eq!(
        native_member_identity(&RuntimeHandle("agent-sandbox:member:uid".into())).unwrap(),
        Some(("member", "uid"))
    );
    for invalid in ["agent-sandbox:", "agent-sandbox:member:", "agent-sandbox:member:uid:other"] {
        assert!(native_member_identity(&RuntimeHandle(invalid.into())).is_err());
    }
}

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
    for field in [OWNER_LABEL, "cma/sandbox", "cma/runtime-generation"] {
        let mut incomplete = request.clone();
        incomplete.metadata.remove(field);
        assert!(matches!(
            name(&incomplete),
            Err(crate::AdapterError::Rejected(detail)) if detail == "CMA runtime identity is missing"
        ));
    }
    assert!(allocation_sandbox_id("sbx-", "").is_err());
    assert!(allocation_sandbox_id("sbx_one", "sbx_one").is_err());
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
