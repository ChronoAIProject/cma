use cma_core_store::lifecycle_transaction::reopen_refusal_rules::{
    refusal_owner_fence, refusal_owner_named, refused_agent_unchanged,
};
use vstd::prelude::*;

verus! {
    pub fn only_a_started_owner_of_this_agent_counts() {
        proof {
            reveal_strlit("a1");
            reveal_strlit("a2");
            assert("a1"@[1] != "a2"@[1]);
        }
        let named = refusal_owner_named("a1", "a1", 1);
        let foreign = refusal_owner_named("a2", "a1", 1);
        let unstarted = refusal_owner_named("a1", "a1", 0);
        assert(named && !foreign && !unstarted); // checks refusal_owner_named_rule with reopen_refusal_client::only_a_started_owner_of_this_agent_counts in reopen_refusal::only_a_started_owner_of_this_agent_counts
    }

    pub fn an_owner_is_fenced_exactly_where_owners_are_recorded() {
        let fenced = refusal_owner_fence(true, Some(true));
        let unnamed = refusal_owner_fence(true, Some(false));
        let missing = refusal_owner_fence(true, None);
        let unowned = refusal_owner_fence(false, None);
        let unexpected = refusal_owner_fence(false, Some(true));
        let ghost exact = fenced is Fence && unnamed is Stale && missing is Stale
            && unowned is Unowned && unexpected is Stale;
        assert(exact); // checks refusal_owner_fence_rule with reopen_refusal_client::an_owner_is_fenced_exactly_where_owners_are_recorded in reopen_refusal::an_owner_is_fenced_exactly_where_owners_are_recorded
    }

    pub fn a_changed_agent_ends_the_refusal() {
        proof {
            reveal_strlit("s1");
            reveal_strlit("s2");
            assert("s1"@[1] != "s2"@[1]);
        }
        let same = refused_agent_unchanged("s1", "s1", 4, 4);
        let moved = refused_agent_unchanged("s2", "s1", 4, 4);
        let newer = refused_agent_unchanged("s1", "s1", 5, 4);
        assert(same && !moved && !newer); // checks refused_agent_unchanged_rule with reopen_refusal_client::a_changed_agent_ends_the_refusal in reopen_refusal::a_changed_agent_ends_the_refusal
    }
}
