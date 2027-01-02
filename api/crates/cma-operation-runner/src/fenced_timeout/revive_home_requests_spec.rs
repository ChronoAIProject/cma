verus! {

#[verifier::prophetic]
pub open spec fn one_revive_answer<Input, Output, F: FnOnce(Input) -> Output>(
    call: F, input: Input,
) -> bool {
    &&& call.requires((input,))
    &&& (exists|answer: Output| #[trigger] call.ensures((input,), answer))
    &&& (forall|left: Output, right: Output|
        #[trigger] call.ensures((input,), left) && #[trigger] call.ensures((input,), right)
            ==> left == right)
}

#[verifier::prophetic]
pub open spec fn revive_home_questions<B, H, L, R, E, V, Build, Next>(
    source: &Result<(B, H, L), E>,
    generation: u64,
    verify: V,
    render: Build,
    advance: Next,
) -> bool
where
    V: FnOnce((H, L)) -> Result<(), E>,
    Build: FnOnce(B) -> Result<R, E>,
    Next: FnOnce((R, u64)) -> (R, R),
{
    source matches Ok((binding, home, lease)) ==> {
        &&& one_revive_answer(verify, (*home, *lease))
        &&& (verify.ensures(((*home, *lease),), Ok(())) ==> {
            &&& one_revive_answer(render, *binding)
            &&& (forall|request: R| #[trigger] render.ensures((*binding,), Ok(request)) ==> {
                &&& one_revive_answer(advance, (request, generation))
                &&& (forall|output: (R, R)| #[trigger] advance.ensures(((request, generation),), output)
                    ==> output.0 == request)
            })
        })
    }
}

#[verifier::prophetic]
pub open spec fn prepare_revive_home_requests_rule<B, H, L, R, E, V, Build, Next>(
    source: &Result<(B, H, L), E>,
    generation: u64,
    verify: V,
    render: Build,
    advance: Next,
    result: &Result<ReviveHomeRequests<B, H, R>, E>,
) -> bool
where
    V: FnOnce((H, L)) -> Result<(), E>,
    Build: FnOnce(B) -> Result<R, E>,
    Next: FnOnce((R, u64)) -> (R, R),
{
    match source {
        Err(error) => *result == Err(*error),
        Ok((binding, home, lease)) => exists|check: Result<(), E>|
            #[trigger] verify.ensures(((*home, *lease),), check) && match check {
                Err(error) => *result == Err(error),
                Ok(()) => exists|request: Result<R, E>|
                    #[trigger] render.ensures((*binding,), request) && match request {
                        Err(error) => *result == Err(error),
                        Ok(previous) => result matches Ok(plan)
                            && plan.binding == *binding && plan.home == *home
                            && plan.previous == previous
                            && advance.ensures(((previous, generation),), (plan.previous, plan.successor)),
                    },
            },
    }
}

}
