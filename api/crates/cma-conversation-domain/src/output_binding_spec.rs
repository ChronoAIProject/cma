verus! {

pub open spec fn output_fence_rule(
    same_agent: bool, sequence: u64, operation: u64, same_time: bool, fences: bool, proves: bool,
) -> bool {
    proves <==> fences && same_time && operation == sequence && same_agent
}

pub open spec fn output_turn_rule(
    same_agent: bool, sequence: u64, started: Option<u64>, turn: u64, same_origin: bool, proves: bool,
) -> bool {
    proves <==> started == Some(sequence) && sequence == turn && same_origin && same_agent
}

}
