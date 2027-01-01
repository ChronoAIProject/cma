use cma_sandbox_ops::agent_worker::connection_batch_rules::{connection_visit_batch, connection_visit_dispatch, ConnectionVisitDispatch};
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


pub fn check_connection_visit_dispatch_rule() {
    let ordinary = [(false, 4u8), (true, 5u8)];
    let requested = [(true, 4u8), (true, 5u8), (false, 6u8)];
    let empty: [(bool, u8); 0] = [];
    let ordinary_dispatch = connection_visit_dispatch(ordinary.as_slice(), false);
    let requested_dispatch = connection_visit_dispatch(requested.as_slice(), false);
    let serial_dispatch = connection_visit_dispatch(requested.as_slice(), true);
    let empty_dispatch = connection_visit_dispatch(empty.as_slice(), false);
    let ghost exact = ordinary_dispatch == ConnectionVisitDispatch::Single
        && requested_dispatch == ConnectionVisitDispatch::Parallel(2)
        && serial_dispatch == ConnectionVisitDispatch::Single
        && empty_dispatch == ConnectionVisitDispatch::Empty;
    assert(exact); // checks connection_visit_dispatch_rule with check_connection_visit_dispatch_rule in retained_connection::connection_visit_dispatch_uses_the_same_original_batch
}

}
