use cma_runtime_wire::agent_sandbox::{network_policy::NativeTemplateNetworkPolicy, network_policy_rules::*};

#[test]
fn network_value_decisions_preserve_exact_bounds() {
    assert!(network_policy_byte_count(65_536));
    assert!(!network_policy_byte_count(65_537));
    assert!(network_policy_list_counts(64, 64));
    assert!(!network_policy_list_counts(65, 64));
    assert!(!network_policy_list_counts(64, 65));
    assert!(network_policy_port_range(None, None));
    assert!(network_policy_port_range(Some(65_535), Some(65_535)));
    assert!(!network_policy_port_range(None, Some(80)));
    assert!(!network_policy_port_range(Some(9090), Some(8080)));
}

#[test]
fn typed_policy_rejects_unknown_and_preserves_raw_order() {
    let value = r#"{"ingress":[{"ports":[{"port":9090,"protocol":"TCP"}]},{"ports":[{"port":8080,"protocol":"UDP"}]}],"egress":[]}"#;
    let policy = NativeTemplateNetworkPolicy::parse(value).unwrap();
    let comparable = NativeTemplateNetworkPolicy::from_rules(policy.ingress().to_vec(), policy.egress().to_vec()).unwrap();
    assert_eq!(policy, comparable);
    assert_eq!(serde_json::to_value(&policy).unwrap(), serde_json::from_str::<serde_json::Value>(value).unwrap());
    assert_eq!(policy.isolation_profile_sha256().unwrap(), cma_runtime_wire::provider_finality::provider_request_digest(&("cma-static-netpol-v1", &policy)).unwrap());
    assert!(NativeTemplateNetworkPolicy::parse(r#"{"ingress":[{"unknown":true}],"egress":[]}"#).is_err());
    assert!(NativeTemplateNetworkPolicy::parse(r#"{"ingress":[{"from":[{"ipBlock":{"cidr":"10.0.0.1/24"}}]}],"egress":[]}"#).is_err());
    assert!(NativeTemplateNetworkPolicy::parse(r#"{"ingress":[{"ports":[{"port":8080,"endPort":80}]}],"egress":[]}"#).is_err());
    assert_eq!(NativeTemplateNetworkPolicy::parse(&" ".repeat(65_537)).unwrap_err().to_string(), "runtime rejected request: native Template network policy exceeds its bound");
}
