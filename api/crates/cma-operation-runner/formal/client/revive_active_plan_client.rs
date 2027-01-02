use cma_operation_runner::fenced_timeout::revive_active_plan::*;
use cma_operation_runner::fenced_timeout::revive_home_requests::one_revive_answer;
use vstd::prelude::*;

verus! {

fn changed_agents(_: ()) -> (result: Result<u8, u8>)
    ensures result == Ok(20),
{
    Ok(20)
}

fn refused_agents(_: ()) -> (result: Result<u8, u8>)
    ensures result == Err(81),
{
    Err(81)
}

fn active_lease(_: ()) -> (result: Option<u8>)
    ensures result == Some(30),
{
    Some(30)
}

fn missing_lease(_: ()) -> (result: Option<u8>)
    ensures result is None,
{
    None
}

fn parent(input: (u8, u8)) -> (result: Result<(u8, Option<u64>), u8>)
    ensures result == if input == (10, 30) { Ok((40, Some(5))) } else { Err(82) },
{
    if input.0 == 10 && input.1 == 30 { Ok((40, Some(5))) } else { Err(82) }
}

fn events(input: (&u8, Option<u64>)) -> (result: (u64, u8))
    ensures result == (input.1.unwrap_or(0), *input.0),
{
    (input.1.unwrap_or(0), *input.0)
}

pub fn active_plan_keeps_first_refusal_and_exact_postimages() {
    let agents = 20u8;
    proof {
        assert(changed_agents.ensures(((),), Ok(20u8)));
        assert(refused_agents.ensures(((),), Err(81u8)));
        assert(active_lease.ensures(((),), Some(30u8)));
        assert(missing_lease.ensures(((),), None));
        assert(parent.ensures(((10u8, 30u8),), Ok((40u8, Some(5u64)))));
        assert(parent.ensures(((11u8, 30u8),), Err(82u8)));
        assert(events.ensures(((&agents, Some(5u64)),), (5u64, 20u8)));
        assert(one_revive_answer(changed_agents, ()));
        assert(one_revive_answer(refused_agents, ()));
        assert(one_revive_answer(active_lease, ()));
        assert(one_revive_answer(missing_lease, ()));
        assert(one_revive_answer(parent, (10u8, 30u8)));
        assert(one_revive_answer(parent, (11u8, 30u8)));
        assert(one_revive_answer(events, (&agents, Some(5u64))));
    }
    let no_source = prepare_revive_active_plan(None, 80u8, refused_agents, missing_lease, parent, events);
    let agent_error = prepare_revive_active_plan(Some(10), 80u8, refused_agents, missing_lease, parent, events);
    let no_lease = prepare_revive_active_plan(Some(10), 80u8, changed_agents, missing_lease, parent, events);
    let parent_error = prepare_revive_active_plan(Some(11), 80u8, changed_agents, active_lease, parent, events);
    let published = prepare_revive_active_plan(Some(10), 80u8, changed_agents, active_lease, parent, events);
    assert(no_source == Err(80u8) && agent_error == Err(81u8) && no_lease == Err(80u8) && parent_error == Err(82u8) && (published matches Ok(plan) && plan.parent == 40 && plan.agents == 20 && plan.events == (5, 20))); // checks prepare_revive_active_plan_rule with revive_active_plan_client::active_plan_keeps_first_refusal_and_exact_postimages in fenced_timeout::revive_active_plan::active_plan_keeps_first_refusal_and_exact_postimages
}

}
