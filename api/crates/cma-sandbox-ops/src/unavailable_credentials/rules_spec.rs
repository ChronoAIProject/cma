verus! {
pub open spec fn provider_authority_reason_rule(result: &str) -> bool {
    result@ == "sandbox credentials require provider authentication authority"@
}
}
