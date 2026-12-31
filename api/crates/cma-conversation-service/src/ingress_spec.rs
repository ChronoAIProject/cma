verus! {

pub open spec fn eligible_proof_rule(count: usize, length: usize, result: bool) -> bool {
    result <==> count == 1 && 0 <= length <= 4096
}

pub open spec fn preview_reuse_rule(proof_count: usize, result: bool) -> bool {
    result <==> proof_count == 0
}

pub open spec fn preserve_body_budget_rule(signed: bool, mixed: bool, observation: bool, result: bool) -> bool {
    result <==> signed && !(observation && !mixed)
}

pub open spec fn refused_observer_rule(mixed: bool, observation: bool, result: bool) -> bool {
    result <==> observation && !mixed
}
}
