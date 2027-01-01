use cma_sandbox_ops::agent_worker::connection_batch_rules::connection_visit_batch;
use vstd::prelude::*;

verus! {

pub fn check_connection_visit_batch_rule() {
    let empty: [(bool, u8); 0] = [];
    let requested = [(true, 5u8), (true, 6u8), (false, 7u8), (true, 8u8)];
    let ordinary = [(false, 5u8), (true, 6u8)];
    let none = connection_visit_batch(empty.as_slice(), false);
    let prefix = connection_visit_batch(requested.as_slice(), false);
    let serial = connection_visit_batch(requested.as_slice(), true);
    let single = connection_visit_batch(ordinary.as_slice(), false);
    assert(none == 0 && prefix == 2 && serial == 1 && single == 1); // checks connection_visit_batch_rule with check_connection_visit_batch_rule in retained_connection::connection_visit_batches_stop_at_the_first_gap_or_cap
}

}
