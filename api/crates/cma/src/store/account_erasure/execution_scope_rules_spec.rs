verus! {

pub open spec fn scope_owner_match(
    candidate: ExecutionScopeCandidate<'_>, owner: Option<&str>, sandbox: Option<&str>,
) -> bool {
    match (owner, sandbox, candidate.retained_sandbox) {
        (Some(owner), Some(sandbox), Some(retained)) =>
            owner@ == candidate.subject@ && sandbox@ == retained@,
        _ => false,
    }
}

pub open spec fn scope_actor_match(candidate: ExecutionScopeCandidate<'_>, actor: Option<&str>) -> bool {
    actor matches Some(actor) && actor@ == candidate.subject@
}

pub open spec fn scope_first_actor(
    candidates: Seq<ExecutionScopeCandidate<'_>>, actor: Option<&str>, end: int, result: Option<usize>,
) -> bool {
    match result {
        Some(i) => 0 <= i < end && scope_actor_match(candidates[i as int], actor)
            && forall |j: int| 0 <= j < i ==> !scope_actor_match(#[trigger] candidates[j], actor),
        None => forall |i: int| 0 <= i < end ==> !scope_actor_match(#[trigger] candidates[i], actor),
    }
}

pub open spec fn erasure_execution_scope_rule(
    candidates: Seq<ExecutionScopeCandidate<'_>>, owner: Option<&str>,
    sandbox: Option<&str>, actor: Option<&str>, result: Option<usize>,
) -> bool {
    if exists |i: int| 0 <= i < candidates.len() && scope_owner_match(#[trigger] candidates[i], owner, sandbox) {
        result matches Some(i) && 0 <= i < candidates.len()
            && scope_owner_match(candidates[i as int], owner, sandbox)
            && forall |j: int| 0 <= j < i ==> !scope_owner_match(#[trigger] candidates[j], owner, sandbox)
    } else {
        scope_first_actor(candidates, actor, candidates.len() as int, result)
    }
}

}
