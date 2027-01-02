use super::NativeTemplateNetworkPolicy;
use serde_json::json;

#[test]
fn native_template_policy_byte_and_list_limits() {
    let raw = r#"{"ingress":[],"egress":[]}"#;
    let exact = format!("{raw}{}", " ".repeat(65536 - raw.len()));
    assert!(NativeTemplateNetworkPolicy::parse(&exact).is_ok());
    assert!(NativeTemplateNetworkPolicy::parse(&(exact + " ")).is_err());
    for count in [64, 65] {
        let rules = vec![json!({}); count];
        for policy in [
            json!({"ingress": rules, "egress":[]}),
            json!({"ingress": [], "egress": rules}),
            json!({"ingress": [{"from": rules}], "egress":[]}),
            json!({"ingress": [], "egress": [{"ports": rules}]}),
            json!({"ingress": [{"from": [{"ipBlock": {
                "cidr": "10.0.0.0/8", "except": vec!["10.1.0.0/16"; count]
            }}]}], "egress":[]}),
        ] {
            assert_eq!(
                NativeTemplateNetworkPolicy::parse(&policy.to_string()).is_ok(),
                count == 64
            );
        }
    }
    let oversized = json!({"ingress": [{"from": [{"podSelector": {
        "matchLabels": {"k": "x".repeat(65536)}
    }}]}], "egress":[]});
    assert!(serde_json::from_value::<NativeTemplateNetworkPolicy>(oversized).is_err());
}

#[test]
fn native_template_policy_ports_preserve_numeric_ranges() {
    for (port, allowed) in [
        (json!({"port":1}), true),
        (
            json!({"port":65535,"endPort":65535,"protocol":"SCTP"}),
            true,
        ),
        (json!({"protocol":"UDP"}), true),
        (json!({"port":0}), false),
        (json!({"port":65536}), false),
        (json!({"port":"control"}), false),
        (json!({"port":80,"endPort":79}), false),
        (json!({"port":80,"endPort":65536}), false),
        (json!({"endPort":80}), false),
        (json!({"port":80,"protocol":"tcp"}), false),
    ] {
        let policy = json!({"ingress":[], "egress":[{"ports":[port]}]});
        assert_eq!(
            NativeTemplateNetworkPolicy::parse(&policy.to_string()).is_ok(),
            allowed
        );
    }
}

#[test]
fn native_template_policy_exclusions_are_strict_subnets() {
    for (parent, child, allowed) in [
        ("10.0.0.0/8", "10.0.0.0/9", true),
        ("10.0.0.0/8", "10.128.0.0/9", true),
        ("10.0.0.0/8", "10.0.0.0/8", false),
        ("10.0.0.0/8", "10.0.0.1/9", false),
        ("10.0.0.0/8", "11.0.0.0/8", false),
        ("::/0", "0.0.0.0/0", false),
        ("::/0", "::1/128", true),
        ("2001:db8::/32", "2001:DB8::/48", false),
        ("2001:db8::1/32", "2001:db8::/48", false),
    ] {
        let policy = json!({"ingress":[{"from":[{"ipBlock":{
            "cidr":parent, "except":[child]
        }}]}], "egress":[]});
        assert_eq!(
            NativeTemplateNetworkPolicy::parse(&policy.to_string()).is_ok(),
            allowed
        );
    }
    let mixed = json!({"ingress":[], "egress":[{"to":[{
        "namespaceSelector":{}, "ipBlock":{"cidr":"10.0.0.0/8"}
    }]}]});
    assert!(NativeTemplateNetworkPolicy::parse(&mixed.to_string()).is_err());
}
