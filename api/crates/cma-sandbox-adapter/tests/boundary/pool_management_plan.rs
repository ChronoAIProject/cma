use cma_sandbox_adapter::management_plan_policy::*;
use cma_sandbox_adapter::{
    management_definition::{decode_pool_definition, encode_pool_definition, PoolDefinitionError},
    native_pool_pod_policy::NativePoolPodPolicy,
};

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
