verus! {

#[verifier::prophetic]
pub open spec fn revive_active_questions<I, A, L, P, V, E, Agents, Lease, Parent, Events>(
    image: Option<I>,
    agents: Agents,
    lease: Lease,
    parent: Parent,
    events: Events,
) -> bool
where
    Agents: FnOnce(()) -> Result<A, E>,
    Lease: FnOnce(()) -> Option<L>,
    Parent: FnOnce((I, L)) -> Result<(P, Option<u64>), E>,
    Events: FnOnce((&A, Option<u64>)) -> V,
{
    image matches Some(image) ==> {
        &&& super::revive_home_requests::one_revive_answer(agents, ())
        &&& (forall|changes: A| #[trigger] agents.ensures(((),), Ok(changes)) ==> {
            &&& super::revive_home_requests::one_revive_answer(lease, ())
            &&& (forall|current: L| #[trigger] lease.ensures(((),), Some(current)) ==> {
                &&& super::revive_home_requests::one_revive_answer(parent, (image, current))
                &&& (forall|written: (P, Option<u64>)|
                    #[trigger] parent.ensures(((image, current),), Ok(written))
                        ==> super::revive_home_requests::one_revive_answer(events, (&changes, written.1)))
            })
        })
    }
}

#[verifier::prophetic]
pub open spec fn prepare_revive_active_plan_rule<I, A, L, P, V, E, Agents, Lease, Parent, Events>(
    image: Option<I>,
    conflict: E,
    agents: Agents,
    lease: Lease,
    parent: Parent,
    events: Events,
    result: &Result<ReviveActivePlan<P, A, V>, E>,
) -> bool
where
    Agents: FnOnce(()) -> Result<A, E>,
    Lease: FnOnce(()) -> Option<L>,
    Parent: FnOnce((I, L)) -> Result<(P, Option<u64>), E>,
    Events: FnOnce((&A, Option<u64>)) -> V,
{
    match image {
        None => *result == Err(conflict),
        Some(image) => exists|agents_answer: Result<A, E>|
            #[trigger] agents.ensures(((),), agents_answer) && match agents_answer {
                Err(error) => *result == Err(error),
                Ok(changes) => exists|lease_answer: Option<L>|
                    #[trigger] lease.ensures(((),), lease_answer) && match lease_answer {
                        None => *result == Err(conflict),
                        Some(current) => exists|parent_answer: Result<(P, Option<u64>), E>|
                            #[trigger] parent.ensures(((image, current),), parent_answer)
                                && match parent_answer {
                                    Err(error) => *result == Err(error),
                                    Ok((written, renewal)) => result matches Ok(plan)
                                        && plan.parent == written && plan.agents == changes
                                        && events.ensures(((&changes, renewal),), plan.events),
                                },
                    },
            },
    }
}

}
