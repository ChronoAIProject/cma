use cma_core_store::agent_observation_lease::observer::rules::refresh_guard;
use vstd::prelude::*;

verus! {
fn the_refresh_claim_names_the_round_and_distinct_clocks() {
    let guard = refresh_guard(3);
    let zero = refresh_guard(0);
    proof { reveal_strlit("$expires_at"); reveal_strlit("$next_refresh_at"); }
    let ghost uses_exact_round_and_clocks = (guard matches Some(guard) && guard.round == 3
        && guard.expiry@ == "$expires_at"@ && guard.refresh@ == "$next_refresh_at"@)
        && zero is None;
    assert(uses_exact_round_and_clocks); // checks observation_refresh_guard_rule with observation_refresh_guard_client::the_refresh_claim_names_the_round_and_distinct_clocks in observation_reads::a_refresh_claims_only_due_custody
}
}
