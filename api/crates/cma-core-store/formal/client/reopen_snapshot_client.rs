use cma_core_store::sandbox_storage::reopen_snapshot::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_an_idle_command_is_bound() {
        let idle = ReopenCommand { counted: 4096, ended: true, leased: false, new_order: true };
        let bound = reopen_command_row(idle);
        let extra = reopen_command_row(ReopenCommand { counted: 4097, ended: true, leased: false, new_order: true });
        let running = reopen_command_row(ReopenCommand { counted: 1, ended: false, leased: false, new_order: true });
        let leased = reopen_command_row(ReopenCommand { counted: 1, ended: true, leased: true, new_order: false });
        let twice = reopen_command_row(ReopenCommand { counted: 2, ended: true, leased: false, new_order: false });
        let ghost refused = extra is NotIdle && running is NotIdle && leased is NotIdle;
        assert(bound is Bound && refused && twice is Duplicate); // checks reopen_command_row_rule with reopen_snapshot_client::only_an_idle_command_is_bound in reopen_snapshot::only_an_idle_command_is_bound
    }

    pub fn a_lane_is_empty_only_without_a_row(row: u64, damaged: u8) {
        let absent = stored_lane::<u64, u8>(None, 0);
        let kept = stored_lane::<u64, u8>(Some(Ok(row)), 0);
        let refused = stored_lane::<u64, u8>(Some(Err(damaged)), 0);
        assert(absent == Ok::<u64, u8>(0) && kept == Ok::<u64, u8>(row) && refused == Err::<u64, u8>(damaged)); // checks stored_lane_rule with reopen_snapshot_client::a_lane_is_empty_only_without_a_row in reopen_snapshot::a_lane_is_empty_only_without_a_row
    }

    pub fn a_lane_needs_every_order_once(orders: &[u64])
        requires orders@ == seq![1u64, 3u64],
    {
        let gap = reopen_lane_complete(2, orders);
        let short = reopen_lane_complete(3, orders);
        proof { assert(!order_in_place(orders@, 1)); }
        assert(!gap && !short); // checks reopen_lane_complete_rule with reopen_snapshot_client::a_lane_needs_every_order_once in reopen_snapshot::a_lane_needs_every_order_once
    }
}
