verus! {

pub open spec fn output_json_payload_rule(bytes: usize, limit: usize, allowed: bool) -> bool {
    allowed <==> bytes <= limit
}

pub open spec fn output_json_node_rule(remaining: usize, next: Option<usize>) -> bool {
    match next { None => remaining == 0, Some(value) => remaining > 0 && value == remaining - 1 }
}

pub open spec fn output_json_depth_rule(depth: usize, limit: usize, allowed: bool) -> bool {
    allowed <==> depth <= limit
}

pub open spec fn output_json_key_rule(key: &str, allowed: bool) -> bool {
    allowed <==> key@ != "$serde_json::private::RawValue"@ && key@ != "$serde_json::private::Number"@
}

pub open spec fn output_json_refusal_rule(refusal: Refusal, reason: &str) -> bool {
    reason@ == match refusal {
        Refusal::Bytes => "runtime output JSON exceeds its byte limit"@,
        Refusal::Nodes => "runtime output JSON exceeds its node limit"@,
        Refusal::Depth => "runtime output JSON exceeds its nesting limit"@,
        Refusal::InvalidJson => "runtime output JSON is malformed"@,
        Refusal::PrivateKey => "runtime output JSON contains a reserved parser key"@,
    }
}

}
