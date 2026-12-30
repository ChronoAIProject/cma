use cma_core_store::reservation_snapshot_witnesses::rules::*;
use vstd::prelude::*;

verus! {
    fn witness_order(active: bool) {
        let without_tail = witnesses(false);
        assert(without_tail.0@[0] == Witness::UnexpectedSeal && without_tail.0@[4] == Witness::AboveHead); // checks reservation_witness_order_rule with reservation_snapshot_witnesses_client::witness_order in reservation_snapshot_witnesses::lookup_stages_keep_the_retained_order_and_only_append_an_active_tail
        assert(without_tail.1.is_none());
        let with_tail = witnesses(true);
        assert(with_tail.1 == Some(Witness::ActiveTail));
        let plan = witnesses(active);
        assert(plan.0@.len() == 5 && plan.0@[1] == Witness::PreviousSeal);
        assert(plan.0@[2] == Witness::Creation && plan.0@[3] == Witness::BelowStart);
        assert(plan.1.is_some() == active);
    }
}
