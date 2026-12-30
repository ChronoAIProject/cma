use cma_sandbox_ops::retained_reaches::{retained_reach_groups, prior_reach_grants, RetainedGrant};
use vstd::prelude::*;

verus! {

pub fn check_retained_reach_groups_rule<'a>(
    original: &'a [u8],
    prior: &'a [u8],
    equal: &'a [u8],
    future: &'a [u8],
) {
    let grants = [
        RetainedGrant { floor: 6, services: prior },
        RetainedGrant { floor: 8, services: future },
        RetainedGrant { floor: 7, services: equal },
    ];
    let groups = retained_reach_groups(original, &grants, 7);
    proof {
        reveal_with_fuel(prior_reach_grants, 5);
        assert(grants@.drop_last().drop_last().drop_last().len() == 0);
        assert(groups@ == seq![original, prior]); // checks retained_reach_groups_rule with retained_reaches_client::check_retained_reach_groups_rule in retained_reach_groups_rule
    }
}

}
