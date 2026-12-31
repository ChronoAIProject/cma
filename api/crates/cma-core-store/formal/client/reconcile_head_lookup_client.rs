use cma_core_store::agent_commands::reconcile_head_lookup::{reconcile_head_lookup, HeadLookup};
use vstd::prelude::*;

verus! {
    pub fn reconcile_head_lookup_admits_only_nonempty_bounded_lists(count: usize, maximum: usize) {
        let at_cap = reconcile_head_lookup(50, 50);
        assert(at_cap == HeadLookup::Read); // checks reconcile_head_lookup_rule with reconcile_head_lookup_client::reconcile_head_lookup_admits_only_nonempty_bounded_lists in reconcile_head_lookup::reconcile_head_lookup_preserves_empty_and_cap
        let first = reconcile_head_lookup(1, 50);
        let empty = reconcile_head_lookup(0, 50);
        let past_cap = reconcile_head_lookup(51, 50);
        assert(first == HeadLookup::Read);
        assert(empty == HeadLookup::Empty);
        assert(past_cap == HeadLookup::Reject);

        let decision = reconcile_head_lookup(count, maximum);
        assert((decision == HeadLookup::Read) <==> (count != 0 && count <= maximum));
        assert((decision == HeadLookup::Empty) <==> (count == 0));
        assert((decision == HeadLookup::Reject) <==> (count > maximum));
    }
}
