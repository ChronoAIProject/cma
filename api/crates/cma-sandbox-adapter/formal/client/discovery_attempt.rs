use cma_sandbox_adapter::connection::next_discovery_attempt;
use vstd::prelude::*;

verus! {

pub fn check_discovery_attempt(timed_out: u32) {
    let next = next_discovery_attempt(timed_out);
    let ghost valid = match next {
        Some(attempt) => 2 <= attempt <= 5 && attempt as int - 1 == timed_out as int,
        None => timed_out == 0 || timed_out > 4,
    };
    assert(valid); // checks next_discovery_attempt_rule with check_discovery_attempt in native_discovery_repeats_only_unanswered_reads
    let before_last = next_discovery_attempt(4);
    let exhausted = next_discovery_attempt(5);
    let unstarted = next_discovery_attempt(0);
    assert(before_last == Some(5) && exhausted.is_none() && unstarted.is_none());
}

}
