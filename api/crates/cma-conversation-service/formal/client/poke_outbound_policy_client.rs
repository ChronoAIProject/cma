use cma_conversation_service::poke_outbound_policy::poke_recent_wake;
use vstd::prelude::*;

verus! {

pub fn check_poke_recent_wake(deadline: u64) {
    let warm_pool = poke_recent_wake(true, Some(deadline));
    let ordinary = poke_recent_wake(false, Some(deadline));
    assert(warm_pool == Ok(Some(deadline))); // checks poke_recent_wake_rule with check_poke_recent_wake in poke_outbound_policy::warm_pool_keeps_the_exact_recent_wake_deadline
    assert(ordinary is Err);
    let fresh = poke_recent_wake::<u64>(false, None);
    assert(fresh == Ok(None));
}

}
