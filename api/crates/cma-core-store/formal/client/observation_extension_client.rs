use cma_core_store::agent_observation_lease::custody_rules::extension_live;
use vstd::prelude::*;

verus! {
fn an_extension_has_at_least_one_renewal_period() {
    let exact = extension_live(16000, 1000, 15000);
    let longer = extension_live(17000, 1000, 15000);
    let earlier = extension_live(15999, 1000, 15000);
    let beyond = extension_live(i64::MAX, i64::MAX - 1, 2);
    assert(exact && longer && !earlier && !beyond); // checks observation_extension_rule with observation_extension_client::an_extension_has_at_least_one_renewal_period in agent_observation_custody::an_extension_keeps_the_exact_live_token
}
}
