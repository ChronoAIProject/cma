use cma_sandbox_adapter::hosted_output_json_budget_policy::*;

#[test]
fn json_budget_keeps_exact_limits() {
    assert!(output_json_payload_allowed(7,7));
    assert!(!output_json_payload_allowed(8,7));
    assert_eq!(output_json_node_remaining(0),None);
    assert_eq!(output_json_node_remaining(1),Some(0));
    assert!(output_json_depth_allowed(64,64));
    assert!(!output_json_depth_allowed(65,64));
}

#[test]
fn json_parser_keys_and_fixed_refusals_are_exact() {
    assert!(!output_json_key_allowed("$serde_json::private::RawValue"));
    assert!(!output_json_key_allowed("$serde_json::private::Number"));
    assert!(output_json_key_allowed("$serde_json::private::RawValueX"));
    assert!(output_json_key_allowed("safe"));
    for (kind, expected) in [
        (Refusal::Bytes,"runtime output JSON exceeds its byte limit"),
        (Refusal::Nodes,"runtime output JSON exceeds its node limit"),
        (Refusal::Depth,"runtime output JSON exceeds its nesting limit"),
        (Refusal::InvalidJson,"runtime output JSON is malformed"),
        (Refusal::PrivateKey,"runtime output JSON contains a reserved parser key"),
    ] {
        assert_eq!(output_json_refusal_reason(kind),expected);
    }
}
