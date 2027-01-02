use cma_conversation_service::observation_query_policy::*;
use vstd::prelude::*;

verus! {

pub fn only_the_sole_exact_decoded_query_key_is_selected() {
    proof {
        reveal_strlit("thread_id");
        reveal_strlit("Thread_id");
        reveal_strlit("follow");
    }
    let tail = observation_unique_query_index(&["follow", "Thread_id", "thread_id"], "thread_id");
    let first = observation_unique_query_index(&["thread_id", "follow"], "thread_id");
    let duplicate = observation_unique_query_index(&["thread_id", "follow", "thread_id"], "thread_id");
    let mixed_case = observation_unique_query_index(&["Thread_id", "follow"], "thread_id");
    let empty = observation_unique_query_index(&[], "thread_id");
    assert(tail == Some(2) && first == Some(0) && duplicate is None && mixed_case is None && empty is None); // checks observation_unique_query_index_rule with observation_query_policy_client::only_the_sole_exact_decoded_query_key_is_selected in observation_query_policy::only_the_sole_exact_decoded_query_key_is_selected
}

}
