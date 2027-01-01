use cma_sandbox_ops::agent_worker::connection_sweep_rules::{
    connection_slice_should_yield, connection_visit_cursor, start_connection_slice, StalledAdmissions,
};
use vstd::prelude::*;

verus! {

pub fn check_connection_slice_start_rule() {
    let absent = start_connection_slice::<u64>(None, StalledAdmissions::One);
    let first = start_connection_slice(Some(41u64), StalledAdmissions::Initial);
    let second = start_connection_slice(first.cursor, first.stalls);
    let rewound = start_connection_slice(second.cursor, second.stalls);
    let ghost exact_progress = absent.cursor is None
        && absent.stalls is One && !absent.rewound
        && first.cursor == Some(41u64) && first.stalls is One && !first.rewound
        && second.cursor == Some(41u64) && second.stalls is Two && !second.rewound
        && rewound.cursor is None && rewound.stalls is Initial && rewound.rewound;
    assert(exact_progress); // checks connection_slice_start_rule with check_connection_slice_start_rule in retained_connection::connection_slice_rewinds_after_two_stalls
}

pub fn check_connection_visit_cursor_rule() {
    let next = connection_visit_cursor("original", false, true);
    let promoted = connection_visit_cursor("original", true, true);
    let ordinary = connection_visit_cursor("original", false, false);
    assert(next == Some("original") && promoted is None && ordinary is None); // checks connection_visit_cursor_rule with check_connection_visit_cursor_rule in retained_connection::connection_sweep_advances_only_after_an_original_order_visit
}

pub fn check_connection_slice_budget_rule() {
    let ready = connection_slice_should_yield(1, Some((10, 10)));
    let earlier = connection_slice_should_yield(1, Some((9, 10)));
    let later = connection_slice_should_yield(1, Some((11, 10)));
    let complete = connection_slice_should_yield(0, Some((11, 10)));
    let unlimited = connection_slice_should_yield(1, None);
    assert(ready && !earlier && later && !complete && !unlimited); // checks connection_slice_budget_rule with check_connection_slice_budget_rule in retained_connection::connection_slice_yields_only_with_remaining_work
}

}
