verus! {
pub open spec fn lifecycle_diagnostic_fresh_rule(failed_before_ready: bool, same_agent: bool, last_seq: u64, observed_seq: u64, same_time: bool, occurred: u64, updated_ms: i64, result: bool) -> bool {
    result <==> (failed_before_ready && same_agent && last_seq == observed_seq && 0 < observed_seq && same_time && 0 <= updated_ms && 1_000 * occurred as int <= updated_ms)
}
pub open spec fn known_preparation_class(class: &str) -> bool {
    class@ == "agent_runtime_rejected"@ || class@ == "agent_runtime_unsupported"@ || class@ == "agent_runtime_unavailable"@ || class@ == "agent_runtime_contract_mismatch"@
}
pub open spec fn lifecycle_preparation_category_rule(same_failure: bool, class: &str, result: Option<&str>) -> bool {
    match result {
        None => !same_failure,
        Some(category) => same_failure && (known_preparation_class(class) ==> category@ == class@)
            && (!known_preparation_class(class) ==> category@ == "agent_preparation_failed"@),
    }
}
pub open spec fn lifecycle_startup_diagnostic_rule(initial_transition: bool, class: &str, result: Option<&str>) -> bool {
    match result {
        None => !initial_transition || (class@ != "agent_startup_deadline"@ && class@ != "agent_startup_refused"@),
        Some(diagnostic) => initial_transition && (
            (class@ == "agent_startup_deadline"@ && diagnostic@ == "agent_startup_deadline: The admitted Agent startup deadline elapsed."@) ||
            (class@ == "agent_startup_refused"@ && diagnostic@ == "agent_startup_refused: The receiver refused the admitted Agent startup."@)),
    }
}
}
