use cma_sandbox_adapter::hosted_context_refresh_mode::*;
use vstd::prelude::*;

verus! {

pub fn exact_goal_absence(observed: bool) {
    let result = admitted_goal_allows_refresh(observed);
    let absent = admitted_goal_allows_refresh(true);
    let retained = admitted_goal_allows_refresh(false);
    assert(result == observed && absent && !retained); // checks admitted_goal_absence_rule with context_refresh_mode::exact_goal_absence in context_refresh_mode::requires_actual_goal_absence
}

}
