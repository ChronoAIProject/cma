use cma_core_store::agent_worker_transaction::startup_source::rules::{live_startup_at, LiveStartup};
use vstd::prelude::*;

verus! {

fn a_start_must_still_hold_both_time_bounds() {
    let row = LiveStartup {
        id: Some("exact"), revision: Some(3), status: Some("starting"), cleanup: false,
        history_sealed: false, lease_until: Some(9), deadline: Some(8),
    };
    let own = live_startup_at(&row, "exact", 3, Some(7));
    let foreign = live_startup_at(&row, "other", 3, Some(7));
    let changed = live_startup_at(&row, "exact", 4, Some(7));
    let expired = live_startup_at(&LiveStartup { lease_until: Some(7), ..row }, "exact", 3, Some(7));
    let late = live_startup_at(&row, "exact", 3, Some(8));
    let no_clock = live_startup_at(&row, "exact", 3, None);
    proof { reveal_strlit("exact"); reveal_strlit("other"); }
    assert(own && !foreign && !changed && !expired && !late && !no_clock); // checks startup_live_row_rule with startup_live_row_client::a_start_must_still_hold_both_time_bounds in startup_source::a_start_ends_by_the_clock_of_the_server
}

}
