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
use serde_json::json;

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
