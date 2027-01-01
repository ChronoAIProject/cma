use cma_sandbox_adapter::provider_volumes::{ProviderPersistentVolumeClaim, ProviderVolume};
use cma_sandbox_adapter::{native_runtime_rendering::*, native_runtime_rendering_policy::*};
use serde_json::json;

#[test]
fn rendering_uses_original_member_generation_and_mounts() {
    assert!(retained_runtime_name_matches(Some("member"), "member"));
    assert!(!retained_runtime_name_matches(Some("other"), "member"));
    assert!(!retained_runtime_name_matches(None, "member"));
    assert!(resumed_runtime_generation(true, 1, 2));
    assert!(resumed_runtime_generation(true, u64::MAX - 1, u64::MAX));
    assert!(!resumed_runtime_generation(true, 0, 1));
    assert!(!resumed_runtime_generation(true, 2, 2));
    assert!(!resumed_runtime_generation(true, 3, 2));
    assert!(!resumed_runtime_generation(false, 1, 2));
    assert!(retained_runtime_mount_count_matches(3, 3));
    assert!(!retained_runtime_mount_count_matches(2, 3));
    assert!(!retained_runtime_mount_count_matches(4, 3));
    let expected = ("home", "/home", "sub", "claim");
    assert!(retained_runtime_mount_matches(
        ("home", "/home", Some("sub"), false, "claim"),
        expected,
    ));
    for observed in [
        ("other", "/home", Some("sub"), false, "claim"),
        ("home", "/other", Some("sub"), false, "claim"),
        ("home", "/home", Some("other"), false, "claim"),
        ("home", "/home", None, false, "claim"),
        ("home", "/home", Some("sub"), true, "claim"),
        ("home", "/home", Some("sub"), false, "other"),
    ] {
        assert!(!retained_runtime_mount_matches(observed, expected));
    }
}

#[test]
fn resumed_template_keeps_other_fields_and_their_order() {
    let mut spec = json!({
        "podTemplate": {"spec": {
            "initContainers": [{"name": "bootstrap"}],
            "containers": [
                {"name": "runtime", "readinessProbe": {"exec": {}}, "image": "runtime-image", "env": []},
                {"name": "sidecar", "readinessProbe": {"exec": {}}}
            ]
        }}
    });
    strip_resumed_native_vct_spec(&mut spec);
    let pod = &spec["podTemplate"]["spec"];
    assert_eq!(pod["initContainers"], json!([]));
    let runtime = pod["containers"][0].as_object().unwrap();
    assert_eq!(runtime["image"], "runtime-image");
    assert_eq!(
        runtime.keys().map(String::as_str).collect::<Vec<_>>(),
        ["name", "image", "env"],
    );
    assert_eq!(pod["containers"][1]["readinessProbe"], json!({"exec": {}}));
    let original = spec.clone();
    strip_readiness_probe(&mut spec);
    assert_eq!(spec, original);
    let mut missing = json!({"podTemplate": {"spec": {"containers": [null]}}});
    let original = missing.clone();
    strip_readiness_probe(&mut missing);
    assert_eq!(missing, original);
}

#[test]
fn retained_runtime_mounts_preserve_order_and_claim() {
    let volume = |name: &str, path: &str, sub: &str| ProviderVolume {
        name: name.into(),
        mount_path: path.into(),
        sub_path: Some(sub.into()),
        read_only: false,
        pvc: ProviderPersistentVolumeClaim {
            claim_name: "original-claim".into(),
            create_if_not_exists: false,
            delete_on_sandbox_termination: false,
        },
    };
    let mut volumes = vec![
        volume("cma-home", "/home", "home"),
        volume("cma-state", "/var/lib/cma-runtime", "state"),
        volume("cma-transfer", "/var/lib/cma-transfer", "transfer"),
    ];
    assert!(retained_runtime_mounts_match(
        &volumes,
        "/home",
        "original-claim"
    ));
    assert!(!retained_runtime_mounts_match(
        &volumes,
        "/home/cma",
        "original-claim"
    ));
    assert!(!retained_runtime_mounts_match(
        &volumes[..2],
        "/home",
        "original-claim"
    ));
    volumes.push(volume("extra", "/extra", "extra"));
    assert!(!retained_runtime_mounts_match(
        &volumes,
        "/home",
        "original-claim"
    ));
    volumes.pop();
    for index in 0..volumes.len() {
        volumes[index].pvc.claim_name = "replacement".into();
        assert!(!retained_runtime_mounts_match(
            &volumes,
            "/home",
            "original-claim"
        ));
        volumes[index].pvc.claim_name = "original-claim".into();
    }
    volumes.swap(1, 2);
    assert!(!retained_runtime_mounts_match(
        &volumes,
        "/home",
        "original-claim"
    ));
}

#[test]
fn complete_retained_runtime_admission_requires_every_original_field() {
    use cma_sandbox_adapter::native_runtime_rendering_policy::retained_runtime_has_reserved_metadata;

    let annotation = "cma/agent-sandbox-spec";
    assert!(!retained_runtime_has_reserved_metadata(&[], annotation));
    assert!(!retained_runtime_has_reserved_metadata(
        &["other", "cma/native"],
        annotation,
    ));
    for keys in [
        ["cma/native-", "other"],
        ["other", "cma/native-home"],
        ["other", annotation],
    ] {
        assert!(retained_runtime_has_reserved_metadata(&keys, annotation));
    }

    let identity = ("hash", "sandbox-id", "4", 2, "owner");
    assert!(retained_runtime_identity_matches(
        ("hash", "sandbox-id", "4", 2, Some("owner")),
        identity,
    ));
    assert!(retained_runtime_identity_matches(
        ("hash", "sandbox-id", "4", 3, Some("owner")),
        identity,
    ));
    for observed in [
        ("other", "sandbox-id", "4", 2, Some("owner")),
        ("hash", "other", "4", 2, Some("owner")),
        ("hash", "sandbox-id", "3", 2, Some("owner")),
        ("hash", "sandbox-id", "4", 1, Some("owner")),
        ("hash", "sandbox-id", "4", 2, Some("other")),
        ("hash", "sandbox-id", "4", 2, None),
    ] {
        assert!(!retained_runtime_identity_matches(observed, identity));
    }

    let launch = ("image", "supervisor");
    assert!(retained_runtime_launch_matches(
        ("image", Some("supervisor"), 1, None, true, false),
        launch,
    ));
    for observed in [
        ("other", Some("supervisor"), 1, None, true, false),
        ("image", Some("other"), 1, None, true, false),
        ("image", None, 0, None, true, false),
        ("image", Some("supervisor"), 2, None, true, false),
        ("image", Some("supervisor"), 1, Some(0), true, false),
        ("image", Some("supervisor"), 1, None, false, false),
        ("image", Some("supervisor"), 1, None, true, true),
    ] {
        assert!(!retained_runtime_launch_matches(observed, launch));
    }

    let environment = ("4", "sandbox-id", "2");
    let observed = (Some("4"), Some("sandbox-id"), Some("2"));
    assert!(retained_runtime_environment_matches(
        observed,
        environment,
        false
    ));
    assert!(!retained_runtime_environment_matches(
        observed,
        environment,
        true
    ));
    for observed in [
        (Some("3"), Some("sandbox-id"), Some("2")),
        (Some("4"), Some("other"), Some("2")),
        (Some("4"), Some("sandbox-id"), None),
    ] {
        assert!(!retained_runtime_environment_matches(
            observed,
            environment,
            false
        ));
    }

    let home = ("home-id", "/home/cma");
    assert!(retained_runtime_environment_home_matches(
        (Some("home-id"), Some("/home/cma"), Some("/home/cma")),
        home,
    ));
    for observed in [
        (None, Some("/home/cma"), Some("/home/cma")),
        (Some("home-id"), Some("/other"), Some("/home/cma")),
        (Some("home-id"), Some("/home/cma"), Some("/other")),
    ] {
        assert!(!retained_runtime_environment_home_matches(observed, home));
    }
}

#[test]
fn upgraded_image_keeps_exact_slots_and_first_error() {
    use cma_sandbox_adapter::lifecycle::LifecycleError;
    let original = json!({
        "volumeClaimTemplates":[{"spec":{"accessModes":["ReadWriteOncePod"]}}],
        "podTemplate":{"spec":{
            "containers":[{"name":"sidecar","image":"keep"},{"name":"runtime","image":"old"}],
            "initContainers":[{"name":"initialize-home","image":"old"},{"name":"other","image":"keep"}],
            "volumes":[{"name":"original"}]
        }}
    });
    let updated = prepare_runtime_template(
        original.clone(),
        RetainedRuntimeVolumeEdit::FreshNative,
        Some("new"),
    )
    .unwrap();
    assert_eq!(
        updated.pointer("/podTemplate/spec/containers/0/image"),
        Some(&json!("keep"))
    );
    assert_eq!(
        updated.pointer("/podTemplate/spec/containers/1/image"),
        Some(&json!("new"))
    );
    assert_eq!(
        updated.pointer("/podTemplate/spec/initContainers/0/image"),
        Some(&json!("new"))
    );
    assert_eq!(
        updated.pointer("/podTemplate/spec/initContainers/1/image"),
        Some(&json!("keep"))
    );
    assert_eq!(updated["operatingMode"], "Running");
    assert_eq!(
        updated["volumeClaimTemplates"],
        original["volumeClaimTemplates"]
    );

    let resumed = prepare_runtime_template(
        original.clone(),
        RetainedRuntimeVolumeEdit::ResumedNative,
        Some("new"),
    )
    .unwrap();
    assert_eq!(
        resumed.pointer("/podTemplate/spec/initContainers"),
        Some(&json!([]))
    );
    let legacy = prepare_runtime_template(
        original.clone(),
        RetainedRuntimeVolumeEdit::Legacy(json!([{"name":"retained"}])),
        None,
    )
    .unwrap();
    assert_eq!(legacy["volumeClaimTemplates"], json!([]));
    assert_eq!(
        legacy.pointer("/podTemplate/spec/volumes"),
        Some(&json!([{"name":"retained"}]))
    );

    let mut invalid = original;
    invalid["podTemplate"]["spec"]["initContainers"] = json!([{"name":"wrong"}]);
    assert!(matches!(
        replace_image(&mut invalid, "new"),
        Err(LifecycleError::Rejected(
            "native runtime template image slot changed"
        ))
    ));
    assert_eq!(
        invalid.pointer("/podTemplate/spec/containers/1/image"),
        Some(&json!("new"))
    );
    invalid["podTemplate"]["spec"]["containers"] = json!(null);
    assert!(matches!(
        replace_image(&mut invalid, "other"),
        Err(LifecycleError::Rejected(
            "native runtime template has no image slot"
        ))
    ));
}

#[test]
fn retained_runtime_hashes_the_unfunded_template() {
    use cma_runtime_wire::provider_finality::provider_request_digest;
    use cma_sandbox_adapter::lifecycle::LifecycleError;
    use kube::ResourceExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    let spec = json!({"operatingMode":"Running","podTemplate":{"spec":{}}});
    let request = json!({"image":{"uri":"original"}});
    let metadata = || RetainedRuntimeMetadata {
        namespace: "native",
        deployment: "worker",
        name: "original-member",
        origin: "original-origin".into(),
        annotations: std::collections::BTreeMap::from([(
            "request-field".into(),
            "preserved".into(),
        )]),
        spec_annotation: "cma/agent-sandbox-spec",
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let member = render_runtime(spec.clone(), &request, metadata(), Some(now + 30)).unwrap();
    assert_eq!(member.name_any(), "original-member");
    assert_eq!(member.namespace().as_deref(), Some("native"));
    assert_eq!(member.labels().get("cma/control-plane").unwrap(), "worker");
    assert_eq!(
        member.annotations().get("request-field").unwrap(),
        "preserved"
    );
    assert_eq!(
        member.annotations().get("cma/native-home-origin").unwrap(),
        "original-origin"
    );
    assert_eq!(
        member
            .annotations()
            .get("cma/native-runtime-request-sha256"),
        Some(&provider_request_digest(&request).unwrap())
    );
    assert_eq!(
        member.annotations().get("cma/agent-sandbox-spec"),
        Some(&provider_request_digest(&spec).unwrap())
    );
    assert!(member.data["spec"]["shutdownTime"].is_string());
    assert_eq!(member.data["spec"]["shutdownPolicy"], "Retain");
    assert_ne!(
        provider_request_digest(&member.data["spec"]).unwrap(),
        provider_request_digest(&spec).unwrap()
    );
    assert!(matches!(
        render_runtime(spec, &request, metadata(), Some(0)),
        Err(LifecycleError::Rejected(
            "funded deadline is expired or exceeds finite coverage"
        ))
    ));
}

#[tokio::test]
async fn provider_reads_preserve_authority_and_first_failure() {
    use cma_sandbox_adapter::lifecycle::LifecycleError;
    use k8s_openapi::api::core::v1::PersistentVolumeClaim;
    use kube::{
        api::{ApiResource, DynamicObject, GroupVersionKind},
        Api, Client,
    };
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        let path = request.uri().path().to_owned();
        recorded.lock().unwrap().push(path.clone());
        let response = match path.as_str() {
            "/api/v1/namespaces/test/persistentvolumeclaims/home-retained" => json!({
                "apiVersion":"v1","kind":"PersistentVolumeClaim",
                "metadata":{"name":"home-retained","uid":"pvc-uid"}
            }),
            "/apis/agents.x-k8s.io/v1beta1/namespaces/test/sandboxes/retained" => json!({
                "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                "metadata":{"name":"retained","uid":"member-uid"}
            }),
            other => panic!("unexpected provider read {other}"),
        };
        async move {
            Ok::<_, std::convert::Infallible>(
                http::Response::builder()
                    .header("Content-Type", "application/json")
                    .body(kube::client::Body::from(
                        serde_json::to_vec(&response).unwrap(),
                    ))
                    .unwrap(),
            )
        }
    });
    let client = Client::new(service, "test");
    let api = ApiResource::from_gvk(&GroupVersionKind::gvk(
        "agents.x-k8s.io",
        "v1beta1",
        "Sandbox",
    ));
    let members: Api<DynamicObject> = Api::namespaced_with(client.clone(), "test", &api);
    let volumes: Api<PersistentVolumeClaim> = Api::namespaced(client, "test");
    let failure = async { Err::<(), _>(LifecycleError::Rejected("original Claim")) };
    let result = read_legacy_runtime(
        failure,
        &volumes,
        || panic!("legacy PVC lookup ran before Claim admission"),
        |_| panic!("legacy rendering followed a refused Claim"),
    )
    .await;
    assert!(matches!(
        result,
        Err(LifecycleError::Rejected("original Claim"))
    ));
    assert!(calls.lock().unwrap().is_empty());

    let result = read_native_runtime(
        async { Err::<(), _>(LifecycleError::Rejected("original Claim")) },
        &volumes,
        &members,
        "home-retained",
        "retained",
        |_| -> Result<(), LifecycleError> { panic!("PVC qualified before Claim") },
        |_, _| panic!("runtime rendered without the original Claim"),
    )
    .await;
    assert!(matches!(
        result,
        Err(LifecycleError::Rejected("original Claim"))
    ));
    assert_eq!(calls.lock().unwrap().len(), 2);

    let (desired, member) = read_native_runtime(
        async { Ok::<_, LifecycleError>(()) },
        &volumes,
        &members,
        "home-retained",
        "retained",
        |pvc| Ok(pvc.metadata.uid.clone().unwrap()),
        |uid, member| {
            assert_eq!(uid, "pvc-uid");
            assert_eq!(member.metadata.uid.as_deref(), Some("member-uid"));
            Ok(member.clone())
        },
    )
    .await
    .unwrap();
    assert_eq!(desired, member);
    assert_eq!(calls.lock().unwrap().len(), 4);

    let legacy = read_legacy_runtime(
        async { Ok::<_, LifecycleError>(()) },
        &volumes,
        || Ok("home-retained".into()),
        |pvc| {
            assert_eq!(pvc.metadata.uid.as_deref(), Some("pvc-uid"));
            Ok(member)
        },
    )
    .await
    .unwrap();
    assert_eq!(legacy, desired);
    assert_eq!(calls.lock().unwrap().len(), 5);
}
