use cma_core_store::agent_control_retry::rules::{pending_length, retry_pending_bytes};
use vstd::prelude::*;

verus! {

fn each_raw_document_is_charged_once() {
    let lengths = [5, 9, 12];
    let empty: [usize; 0] = [];
    let large = [usize::MAX, 1];
    proof {
        let sizes = seq![5usize, 9usize, 12usize];
        let huge = seq![usize::MAX, 1usize];
        assert(lengths@ =~= sizes);
        assert(empty@ =~= Seq::<usize>::empty());
        assert(large@ =~= huge);
        reveal_with_fuel(pending_length, 4);
        assert(sizes.take(2) =~= seq![5usize, 9usize]);
        assert(sizes.take(2).take(1) =~= seq![5usize]);
        assert(sizes.take(2).take(1).take(0) =~= Seq::<usize>::empty());
        assert(pending_length(sizes) == 26);
        assert(huge.take(1) =~= seq![usize::MAX]);
        assert(huge.take(1).take(0) =~= Seq::<usize>::empty());
        assert(pending_length(huge) == usize::MAX as nat + 1);
    }
    let total = retry_pending_bytes(&lengths);
    let zero = retry_pending_bytes(&empty);
    let saturated = retry_pending_bytes(&large);
    assert(total == 26 && zero == 0 && saturated == usize::MAX); // checks retry_pending_bytes_rule with retry_pending_bytes_client::each_raw_document_is_charged_once in control_retry::a_full_log_uses_the_reserve
}

}
