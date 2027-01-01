use cma_core_store::agent_worker_transaction::publication_log::rules::*;
use vstd::prelude::*;

verus! {

fn entries_follow_the_head_without_a_gap() {
    let first = log_position(40, 0);
    let third = log_position(40, 2);
    assert(first == 41 && third == 43); // checks log_position_rule with publication_log_client::entries_follow_the_head_without_a_gap in publication_log::the_batch_follows_the_current_head
}

}
