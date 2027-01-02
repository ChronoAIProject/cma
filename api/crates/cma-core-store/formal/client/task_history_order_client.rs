use cma_core_store::agent_task_status::rules::task_history_order;
use vstd::prelude::*;

verus! {
fn the_query_takes_the_highest_sequence() {
    let order = task_history_order();
    assert(order == -1); // checks task_history_order_rule with task_history_order_client::the_query_takes_the_highest_sequence in agent_task_status::a_ready_agent_is_read_with_up_to_three_lookups
}
}
