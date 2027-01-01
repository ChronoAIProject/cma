verus! {

pub open spec fn running_member_ready_pending_rule(
    generation: Option<i64>,
    observed_generation: Option<i64>,
    condition_type: Option<&str>,
    condition_status: Option<&str>,
    runtime_started: bool,
) -> bool {
    &&& runtime_started
    &&& matches!(generation, Some(current) if current > 0 && observed_generation == Some(current))
    &&& match (condition_type, condition_status) {
        (Some(kind), Some(status)) => kind@ == "Ready"@ && status@ == "False"@,
        _ => false,
    }
}

}
