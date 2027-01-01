use cma_sandbox_adapter::management_plan_policy::*;
use cma_sandbox_adapter::{
    management_definition::{
        decode_pool_definition, encode_pool_definition, project_native_sandbox_spec,
        render_native_pool_resource, NativePoolResource, PoolDefinitionError,
    },
    management_target_policy::{
        pool_sandbox_selector_template, pool_template_network, PoolTemplateNetwork,
    },
    native_pool_pod_policy::NativePoolPodPolicy,
};
use serde_json::{json, Value};

#[test]
fn configuration_requires_scope_and_rebuilt_plan() {
    let scope = ("ns", "deploy");
    assert!(pool_plan_scope_matches(scope, scope));
    assert!(!pool_plan_scope_matches(("other", "deploy"), scope));
    assert!(!pool_plan_scope_matches(("ns", "other"), scope));
    assert!(pool_plan_authority_matches(true, Some(true)));
    assert!(!pool_plan_authority_matches(false, Some(true)));
    assert!(!pool_plan_authority_matches(true, Some(false)));
    assert!(!pool_plan_authority_matches(true, None));
}

#[test]
fn cold_pool_authority_retains_both_checks_and_template_identity() {
    let uid = Some("template-uid");
    assert!(pool_cold_authority_matches(true, true, uid, "template-uid"));
    assert!(!pool_cold_authority_matches(
        false,
        true,
        uid,
        "template-uid"
    ));
    assert!(!pool_cold_authority_matches(
        true,
        false,
        uid,
        "template-uid"
    ));
    assert!(!pool_cold_authority_matches(true, true, uid, "other"));
    assert!(!pool_cold_authority_matches(true, true, None, "other"));
    assert!(pool_cold_authority_matches(true, true, None, ""));
}

#[test]
fn retained_pool_binding_checks_each_identity_field() {
    let expected = ("digest", "template", "pool");
    let uids = ("template-uid", "pool-uid");
    assert!(pool_retained_binding_matches(expected, expected, uids));
    for retained in [
        ("different", "template", "pool"),
        ("digest", "different", "pool"),
        ("digest", "template", "different"),
    ] {
        assert!(!pool_retained_binding_matches(retained, expected, uids));
    }
    for uids in [("", "pool-uid"), ("template-uid", "")] {
        assert!(!pool_retained_binding_matches(expected, expected, uids));
    }
}

#[test]
fn pool_claim_name_keeps_only_the_original_string() {
    use cma_sandbox_adapter::native_vct_recovery_policy::native_recovery_claim_name;

    assert!(native_recovery_claim_name("original", "original"));
    assert!(!native_recovery_claim_name("original", "original-other"));
    assert!(!native_recovery_claim_name("original", ""));
}

#[test]
fn pool_definition_preserves_wire_bytes_and_read_bound() {
    let policy = NativePoolPodPolicy::<String> {
        runtime_class: None,
        service_account: "service".into(),
        image_pull_secrets: vec!["pull".into()],
        template_network_policy: None,
        fs_group_change_policy: None,
    };
    let encoded = encode_pool_definition(&7, policy.clone()).unwrap();
    assert_eq!(
        encoded,
        r#"{"spec":7,"pod_policy":{"runtime_class":null,"service_account":"service","image_pull_secrets":["pull"]}}"#
    );
    let decoded = decode_pool_definition::<u32, String>(Some(&encoded)).unwrap();
    assert_eq!(decoded.spec, 7);
    assert_eq!(decoded.pod_policy, policy);

    let last = format!("{encoded}{}", " ".repeat(131_072 - encoded.len()));
    assert!(decode_pool_definition::<u32, String>(Some(&last)).is_ok());
    let too_long = last + " ";
    for encoded in [None, Some(too_long.as_str())] {
        assert!(matches!(
            decode_pool_definition::<u32, String>(encoded),
            Err(PoolDefinitionError::MissingOrOversized)
        ));
    }
    let extra = encoded.replacen(r#""spec":7"#, r#""spec":7,"extra":false"#, 1);
    for encoded in ["{}", extra.as_str()] {
        assert!(matches!(
            decode_pool_definition::<u32, String>(Some(encoded)),
            Err(PoolDefinitionError::Malformed)
        ));
    }
}

#[test]
fn pool_resource_preserves_original_template_and_fence() {
    let mut template = serde_json::from_value(json!({
        "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
        "kind": "SandboxTemplate",
        "metadata": {"name": "retained-template", "uid": "retained-template-uid"},
    }))
    .unwrap();
    let resource = || NativePoolResource {
        name: "retained-pool",
        namespace: "qualified-namespace",
        deployment: "owner-deployment",
        digest: "original-config-digest",
        definition: r#"{"spec":7,"pod_policy":{"service_account":"service"}}"#,
    };
    for (fence, expected_annotation) in [
        (None, None),
        (Some(0), Some("0")),
        (Some(73), Some("73")),
        (Some(u64::MAX), Some("18446744073709551615")),
    ] {
        let pool = render_native_pool_resource(resource(), &template, 1_000, fence).unwrap();
        let mut expected = json!({
            "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
            "kind": "SandboxWarmPool",
            "metadata": {
                "name": "retained-pool",
                "namespace": "qualified-namespace",
                "labels": {"cma/control-plane": "owner-deployment"},
                "annotations": {
                    "cma/native-pool-config": "original-config-digest",
                    "cma/native-pool-definition": resource().definition,
                    "cma/pool-template-uid": "retained-template-uid",
                },
            },
            "spec": {
                "replicas": 1_000,
                "sandboxTemplateRef": {"name": "retained-template"},
                "updateStrategy": {"type": "OnReplenish"},
            },
        });
        if let Some(value) = expected_annotation {
            expected["metadata"]["annotations"]["cma/pool-op-fence"] = json!(value);
        }
        assert_eq!(json!(pool), expected);
    }
    template.metadata.uid = None;
    assert!(render_native_pool_resource(resource(), &template, 0, None).is_err());
}

#[test]
fn sandbox_projection_keeps_only_the_requested_controller_label() {
    let expected = json!({
        "volumeClaimTemplates": [{"metadata": {"name": "home"}}],
        "podTemplate": {
            "metadata": {"labels": {"cma.io/netpol-profile": "original-static"}},
            "spec": {"containers": [{"name": "runtime"}]},
        },
        "service": false,
    });
    let mut original = expected.clone();
    original["volumeClaimTemplatesPolicy"] = json!("Disallowed");
    original["networkPolicyManagement"] = json!("Managed");
    original["networkPolicy"] = json!({"ingress": []});
    let template = serde_json::from_value(json!({
        "apiVersion": "extensions.agents.x-k8s.io/v1beta1",
        "kind": "SandboxTemplate",
        "metadata": {"name": "observation-name"},
        "spec": original,
    }))
    .unwrap();

    let absent = pool_sandbox_selector_template::<u8>(None, "binding-template");
    assert_eq!(project_native_sandbox_spec(&template, absent), expected);
    let selected = pool_sandbox_selector_template(Some(&1u8), "binding-template");
    let mut expected_managed = expected;
    expected_managed["podTemplate"]["metadata"]["labels"]
        ["agents.x-k8s.io/sandbox-template-ref-hash"] = json!("b7a0f683");
    assert_eq!(
        project_native_sandbox_spec(&template, selected),
        expected_managed
    );
    assert_eq!(template.data["spec"], original);
}

#[test]
fn pool_template_network_keeps_static_legacy_and_absent_policy() {
    let explicit = json!({"ingress": [{"from": []}], "egress": []});
    assert_eq!(
        pool_template_network(true, Some(&explicit)),
        PoolTemplateNetwork::Static(Some(&explicit)),
    );
    assert_eq!(
        pool_template_network(false, Some(&explicit)),
        PoolTemplateNetwork::Managed(&explicit),
    );
    assert_eq!(
        pool_template_network::<serde_json::Value>(true, None),
        PoolTemplateNetwork::Static(None),
    );
    assert_eq!(
        pool_template_network::<serde_json::Value>(false, None),
        PoolTemplateNetwork::Default,
    );
}

#[test]
fn native_template_preserves_original_home_and_pod_fields() {
    use cma_runtime_wire::{
        home_volume::{HomeVolumeMode, HomeVolumePolicy},
        runtime::RuntimeImage,
    };
    use cma_sandbox_adapter::{
        management_definition::{
            render_native_template_resource, NativeTemplateNetwork, NativeTemplateResource,
        },
        native_pool_pod_policy::NativeFsGroupChangePolicy,
    };

    let image = RuntimeImage {
        uri: "runtime:fixture".into(),
        ..Default::default()
    };
    let pulls = ["first-pull".into(), "second-pull".into()];
    let managed = json!({"ingress":[{"ports":[{"port":9090}]}]});
    let cases = [
        (
            HomeVolumeMode::LegacySnapshot,
            "/home/cma",
            None,
            (99, 63),
            NativeTemplateNetwork::Managed(&managed),
        ),
        (
            HomeVolumeMode::NativeVctEmptyV1,
            "/home/cma",
            Some(("native-vct-empty-v1", "--initialize-home", "100m", "65Mi")),
            (99, 65),
            NativeTemplateNetwork::Static(None),
        ),
        (
            HomeVolumeMode::NativeVctFullHomeV2,
            "/home",
            Some((
                "native-vct-full-home-v2",
                "--initialize-home-tree",
                "101m",
                "64Mi",
            )),
            (101, 63),
            NativeTemplateNetwork::Static(Some("profile-label".into())),
        ),
        (
            HomeVolumeMode::NativeVctFullHomeV2,
            "/home",
            Some((
                "native-vct-full-home-v2",
                "--initialize-home-tree",
                "100m",
                "64Mi",
            )),
            (100, 64),
            NativeTemplateNetwork::Default,
        ),
    ];
    for (mode, mount, initializer, (cpu_millis, memory_mib), network) in cases {
        let home = HomeVolumePolicy {
            mode,
            storage_class: "retained-class".into(),
            capacity_gib: 7,
            template_name: "retained-seed".into(),
            template_generation: "retained-seed-uid".into(),
        };
        let original_labels = json!({"cma/control-plane":"original-deployment","cma/pool-config":"original-digest-label"});
        let qualified = initializer.is_some();
        let (network_mode, network_payload, profile) = match &network {
            NativeTemplateNetwork::Managed(_) => (Some("Managed"), Some(&managed), None),
            NativeTemplateNetwork::Static(profile) => (Some("Unmanaged"), None, profile.clone()),
            NativeTemplateNetwork::Default => (None, None, None),
        };
        let actual = render_native_template_resource(
            NativeTemplateResource {
                name: "original-template",
                namespace: "original-namespace",
                deployment: "original-deployment",
                digest: "recorded-digest",
                digest_label: "original-digest-label",
                home: &home,
                image: &image,
                cpu_millis,
                memory_mib,
                service_account: "runtime-account",
                image_pull_secrets: &pulls,
                runtime_class: qualified.then_some("runtime-class"),
                fs_group_change_policy: qualified
                    .then_some(NativeFsGroupChangePolicy::OnRootMismatch),
            },
            network,
        )
        .unwrap();
        let actual = serde_json::to_value(actual).unwrap();
        assert_eq!(actual["apiVersion"], "extensions.agents.x-k8s.io/v1beta1");
        assert_eq!(actual["kind"], "SandboxTemplate");
        assert_eq!(
            actual["metadata"],
            json!({
                "name":"original-template","namespace":"original-namespace","labels":original_labels,
                "annotations":{"cma/native-pool-config":"recorded-digest"}
            })
        );

        let spec = &actual["spec"];
        assert_eq!(spec["service"], false);
        assert_eq!(spec["volumeClaimTemplatesPolicy"], "Disallowed");
        assert_eq!(
            spec.get("networkPolicyManagement").and_then(|v| v.as_str()),
            network_mode
        );
        assert_eq!(spec.get("networkPolicy"), network_payload);
        let mut pod_labels = original_labels;
        if let Some(profile) = profile {
            pod_labels["cma.io/netpol-profile"] = json!(profile);
        }
        assert_eq!(spec["podTemplate"]["metadata"]["labels"], pod_labels);
        let pod = &spec["podTemplate"]["spec"];
        assert_eq!(pod["serviceAccountName"], "runtime-account");
        assert_eq!(
            pod["imagePullSecrets"],
            json!([{"name":"first-pull"},{"name":"second-pull"}])
        );
        assert_eq!(
            pod.get("runtimeClassName").and_then(|v| v.as_str()),
            qualified.then_some("runtime-class")
        );
        assert_eq!(
            pod["securityContext"]
                .get("fsGroupChangePolicy")
                .and_then(|v| v.as_str()),
            qualified.then_some("OnRootMismatch")
        );
        for key in [
            "automountServiceAccountToken",
            "hostNetwork",
            "hostPID",
            "hostIPC",
            "shareProcessNamespace",
        ] {
            assert_eq!(pod[key], false, "{key}");
        }
        let runtime = &pod["containers"][0];
        assert_eq!(runtime["image"], "runtime:fixture");
        assert_eq!(
            runtime["command"],
            json!(["/usr/local/bin/layer4-runtime", "--wait-for-assignment"])
        );
        assert_eq!(
            runtime["readinessProbe"],
            json!({
                "exec":{"command":["/usr/bin/test","-S","/var/lib/cma-runtime/assignment.sock"]},
                "periodSeconds":1,"timeoutSeconds":5
            })
        );
        assert_eq!(
            runtime["volumeMounts"],
            json!([
                {"name":"home","mountPath":mount,"subPath":"home","readOnly":false},
                {"name":"home","mountPath":"/var/lib/cma-runtime","subPath":"state","readOnly":false},
                {"name":"home","mountPath":"/var/lib/cma-transfer","subPath":"transfer","readOnly":false}
            ])
        );
        let quantity = json!({"cpu":format!("{cpu_millis}m"),"memory":format!("{memory_mib}Mi")});
        assert_eq!(
            runtime["resources"],
            json!({"requests":quantity,"limits":quantity})
        );
        let claim = &spec["volumeClaimTemplates"][0];
        assert_eq!(claim["metadata"]["name"], "home");
        assert_eq!(
            claim["metadata"]["labels"],
            json!({"cma/pool-config":"original-digest-label"})
        );
        assert_eq!(claim["spec"]["storageClassName"], "retained-class");
        assert_eq!(claim["spec"]["accessModes"], json!(["ReadWriteOncePod"]));
        assert_eq!(claim["spec"]["volumeMode"], "Filesystem");
        assert_eq!(
            claim["spec"]["resources"],
            json!({"requests":{"storage":"7Gi"}})
        );
        if let Some((layout, command, cpu, memory)) = initializer {
            assert_eq!(
                claim["metadata"]["annotations"],
                json!({"cma/home-layout":layout})
            );
            assert_eq!(claim["spec"].get("dataSource"), None);
            assert_eq!(
                pod["initContainers"],
                json!([{
                    "name":"initialize-home","image":"runtime:fixture",
                    "command":["/usr/local/bin/layer4-runtime",command,"/mnt/cma-home"],
                    "args":[],"env":[],"envFrom":[],
                    "securityContext":{"allowPrivilegeEscalation":false,"privileged":false,
                        "runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,
                        "seccompProfile":{"type":"RuntimeDefault"},"capabilities":{"drop":["ALL"]}},
                    "resources":{"requests":{"cpu":"10m","memory":"16Mi"},"limits":{"cpu":cpu,"memory":memory}},
                    "volumeMounts":[{"name":"home","mountPath":"/mnt/cma-home","readOnly":false}]
                }])
            );
        } else {
            assert_eq!(
                claim["metadata"]["annotations"],
                json!({"cma/pool-seed-uid":"retained-seed-uid"})
            );
            assert_eq!(
                claim["spec"]["dataSource"],
                json!({
                    "apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot","name":"retained-seed"
                })
            );
            assert_eq!(pod["initContainers"], json!([]));
        }
    }
}

#[test]
fn native_claim_resource_keeps_request_and_original_fence() {
    use cma_sandbox_adapter::{
        management_definition::{render_native_claim_resource, NativeClaimResource},
        management_target_policy::NativeClaimFence,
    };

    let request = r#"{"pool":{"name":"retained-pool"},"request":"original"}"#;
    let resource = || NativeClaimResource {
        name: "claim-name",
        namespace: "claim-namespace",
        deployment: "claim-owner",
        pool_name: "retained-pool",
        request_digest: "retained-request-digest",
        request,
    };
    let legacy = render_native_claim_resource(resource(), None).unwrap();
    let expected = json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1",
        "kind":"SandboxClaim",
        "metadata":{
            "name":"claim-name","namespace":"claim-namespace",
            "labels":{"cma/control-plane":"claim-owner"},
            "annotations":{"cma/native-pool-config":"retained-request-digest","cma/pool-claim-request":request}
        },
        "spec":{"warmPoolRef":{"name":"retained-pool"}}
    });
    assert_eq!(serde_json::to_value(legacy).unwrap(), expected);
    for (number, decimal) in [(0, "0"), (73, "73"), (u64::MAX, "18446744073709551615")] {
        let fenced = render_native_claim_resource(
            resource(),
            Some(NativeClaimFence {
                op_id: "original-op",
                op_fence: number,
                claim_key: "original-key",
            }),
        )
        .unwrap();
        let mut expected = expected.clone();
        let annotations = &mut expected["metadata"]["annotations"];
        annotations["cma/op-id"] = json!("original-op");
        annotations["cma/op-fence"] = json!(decimal);
        annotations["cma/pool-claim-key"] = json!("original-key");
        assert_eq!(serde_json::to_value(fenced).unwrap(), expected);
    }
}

#[test]
fn recorded_pool_image_only_accepts_the_historical_pair() {
    use RecordedPoolImageAdmission::{AcceptHistorical, CheckCurrent, RefuseHistorical};
    for (contract, bootstrap, expected) in [
        (Some("3"), Some("1"), AcceptHistorical),
        (Some("3"), Some("2"), RefuseHistorical),
        (Some("3"), None, RefuseHistorical),
        (Some("4"), Some("1"), CheckCurrent),
        (None, Some("1"), CheckCurrent),
    ] {
        assert_eq!(recorded_pool_image_admission(contract, bootstrap), expected);
    }
}

#[test]
fn pool_spec_keeps_layout_and_serialized_byte_bound() {
    assert!(pool_spec_layout_allowed(false, None, "2"));
    assert!(pool_spec_layout_allowed(true, Some("2"), "2"));
    assert!(!pool_spec_layout_allowed(true, Some("1"), "2"));
    assert!(!pool_spec_layout_allowed(true, None, "2"));
    assert!(pool_spec_bytes_fit(65_536));
    assert!(!pool_spec_bytes_fit(65_537));
}

#[test]
fn pool_spec_refuses_uri_whitespace_and_bad_provider_fields() {
    let admitted_uri = "a".repeat(2048);
    let original = PoolSpecFields {
        uri: &admitted_uri,
        repository: "pool",
        digest_valid: true,
        cpu_millis: 1_048_576,
        memory_mib: 1,
        storage_class_valid: true,
        native_home: true,
        seed_name_valid: false,
    };
    assert!(pool_spec_fields_allowed(original));
    let oversized = admitted_uri.clone() + "a";
    for fields in [
        PoolSpecFields {
            uri: &oversized,
            ..original
        },
        PoolSpecFields {
            uri: "image\u{2003}digest",
            ..original
        },
        PoolSpecFields {
            repository: "",
            ..original
        },
        PoolSpecFields {
            digest_valid: false,
            ..original
        },
        PoolSpecFields {
            storage_class_valid: false,
            ..original
        },
        PoolSpecFields {
            native_home: false,
            ..original
        },
        PoolSpecFields {
            cpu_millis: 1_048_577,
            ..original
        },
        PoolSpecFields {
            memory_mib: 0,
            ..original
        },
    ] {
        assert!(!pool_spec_fields_allowed(fields), "{}", fields.uri);
    }
    assert!(pool_image_uri_has_whitespace("image\u{2003}digest"));
    assert!(!pool_image_uri_has_whitespace("image@digest"));
}

#[test]
fn retained_record_fields_and_generation_keep_the_original_shape() {
    use cma_sandbox_adapter::{
        pool_model_records::{NativePoolBinding, NativePoolClaim, NativePoolConfiguration},
        pool_model_records_policy::{pool_generation_is_zero, pool_logical_shape_matches},
    };
    let config = json!({"spec":{"generation":4},"pod_policy":{"service_account":"runtime"},
        "namespace":"namespace","deployment":"deployment","config_sha256":"config-digest"});
    let binding = json!({"spec":{"generation":4},"pod_policy":{"service_account":"runtime","runtime_class":null,"image_pull_secrets":[]},
        "name":"pool","uid":"pool-uid","template_name":"template","template_uid":"template-uid",
        "config_sha256":"config-digest"});
    let claim = json!({"request":{"runtime_generation":7},"name":"claim","uid":"claim-uid",
        "resource_version":"11","sandbox_name":null});
    for (expected, kind) in [(config, "config"), (binding, "binding"), (claim, "claim")] {
        let actual = match kind {
            "config" => serde_json::to_value(
                serde_json::from_value::<NativePoolConfiguration<Value, Value>>(expected.clone())
                    .unwrap(),
            )
            .unwrap(),
            "binding" => serde_json::to_value(
                serde_json::from_value::<NativePoolBinding<Value, Value>>(expected.clone())
                    .unwrap(),
            )
            .unwrap(),
            _ => serde_json::to_value(
                serde_json::from_value::<NativePoolClaim<Value>>(expected.clone()).unwrap(),
            )
            .unwrap(),
        };
        assert_eq!(actual, expected);
        let mut extra = actual;
        extra["unknown"] = json!(1);
        let rejected = match kind {
            "config" => {
                serde_json::from_value::<NativePoolConfiguration<Value, Value>>(extra).is_err()
            }
            "binding" => serde_json::from_value::<NativePoolBinding<Value, Value>>(extra).is_err(),
            _ => serde_json::from_value::<NativePoolClaim<Value>>(extra).is_err(),
        };
        assert!(rejected, "{kind}");
    }
    assert!(pool_generation_is_zero(&0));
    assert!(!pool_generation_is_zero(&1));
    let shape = (false, 100, 200);
    assert!(pool_logical_shape_matches(shape, shape, true, true));
    assert!(!pool_logical_shape_matches(
        shape,
        (false, 100, 201),
        true,
        true
    ));
    assert!(!pool_logical_shape_matches(shape, shape, true, false));
}

#[test]
fn claim_authority_refuses_a_bad_pull_secret_in_either_position() {
    use cma_sandbox_adapter::pool_claim_admission::{
        pool_claim_authority_allowed, pool_claim_pull_secrets_valid, PoolClaimAuthority,
    };
    let valid = ["secret-a".to_owned(), "secret-b".to_owned()];
    let original = PoolClaimAuthority {
        runtime_generation: 1,
        home_matches: true,
        digest_valid: true,
        service_account: "service",
        runtime_class: None,
        pull_secrets: &valid,
        pool_name: "pool",
        pool_uid: "pool-uid",
        template_name: "template",
        template_uid: "template-uid",
    };
    assert!(pool_claim_authority_allowed(original));
    assert!(pool_claim_pull_secrets_valid(&[]));
    for index in [0, 1] {
        let mut rejected = valid.clone();
        rejected[index] = "Bad".to_owned();
        assert!(!pool_claim_authority_allowed(PoolClaimAuthority {
            pull_secrets: &rejected,
            ..original
        }));
    }
    assert!(!pool_claim_authority_allowed(PoolClaimAuthority {
        template_uid: "",
        ..original
    }));
}

#[test]
fn current_pool_assignment_refuses_missing_or_wrong_labels() {
    assert!(current_pool_assignment_label_matches(Some("1"), "1"));
    for label in [None, Some(""), Some("2"), Some("1 ")] {
        assert!(!current_pool_assignment_label_matches(label, "1"));
    }
}
