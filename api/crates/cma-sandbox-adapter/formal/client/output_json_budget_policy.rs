use cma_sandbox_adapter::hosted_output_json_budget_policy::*;
use vstd::prelude::*;

verus! {

pub fn payload(bytes: usize, limit: usize) {
    let actual = output_json_payload_allowed(bytes,limit);
    let equal = output_json_payload_allowed(7,7);
    let excess = output_json_payload_allowed(8,7);
    assert(actual == (bytes <= limit) && equal && !excess); // checks output_json_payload_rule with output_json_budget_policy::payload in output_json_budget_policy::json_budget_keeps_exact_limits
}

pub fn node(remaining: usize) {
    let actual = output_json_node_remaining(remaining);
    let empty = output_json_node_remaining(0);
    let last = output_json_node_remaining(1);
    assert((match actual { None=>remaining==0, Some(next)=> remaining>0 && next==remaining-1 }) && empty is None && last == Some(0)); // checks output_json_node_rule with output_json_budget_policy::node in output_json_budget_policy::json_budget_keeps_exact_limits
}

pub fn depth(depth: usize, limit: usize) {
    let actual = output_json_depth_allowed(depth,limit);
    let equal = output_json_depth_allowed(64,64);
    let excess = output_json_depth_allowed(65,64);
    assert(actual == (depth <= limit) && equal && !excess); // checks output_json_depth_rule with output_json_budget_policy::depth in output_json_budget_policy::json_budget_keeps_exact_limits
}

pub fn key(key: &str) {
    let actual = output_json_key_allowed(key);
    let raw = output_json_key_allowed("$serde_json::private::RawValue");
    let number = output_json_key_allowed("$serde_json::private::Number");
    proof { reveal_strlit("safe"); reveal_strlit("$serde_json::private::RawValue"); reveal_strlit("$serde_json::private::Number"); assert("safe"@.len() == 4); }
    let safe = output_json_key_allowed("safe");
    assert(actual == (key@ != "$serde_json::private::RawValue"@ && key@ != "$serde_json::private::Number"@) && !raw && !number && safe); // checks output_json_key_rule with output_json_budget_policy::key in output_json_budget_policy::json_parser_keys_and_fixed_refusals_are_exact
}

pub fn reason(kind: Refusal) {
    let actual = output_json_refusal_reason(kind);
    let bytes = output_json_refusal_reason(Refusal::Bytes);
    let nodes = output_json_refusal_reason(Refusal::Nodes);
    let depth = output_json_refusal_reason(Refusal::Depth);
    let malformed = output_json_refusal_reason(Refusal::InvalidJson);
    let private = output_json_refusal_reason(Refusal::PrivateKey);
    assert(actual@ == match kind { Refusal::Bytes=>"runtime output JSON exceeds its byte limit"@, Refusal::Nodes=>"runtime output JSON exceeds its node limit"@, Refusal::Depth=>"runtime output JSON exceeds its nesting limit"@, Refusal::InvalidJson=>"runtime output JSON is malformed"@, Refusal::PrivateKey=>"runtime output JSON contains a reserved parser key"@ } && bytes@=="runtime output JSON exceeds its byte limit"@ && nodes@=="runtime output JSON exceeds its node limit"@ && depth@=="runtime output JSON exceeds its nesting limit"@ && malformed@=="runtime output JSON is malformed"@ && private@=="runtime output JSON contains a reserved parser key"@); // checks output_json_refusal_rule with output_json_budget_policy::reason in output_json_budget_policy::json_parser_keys_and_fixed_refusals_are_exact
}

}
