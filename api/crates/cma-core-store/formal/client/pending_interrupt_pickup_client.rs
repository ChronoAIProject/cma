use cma_core_store::agent_commands::pickup::rules::{
    checked_pair, pending_interrupts, permits_discovery, plan, writes_cursor,
};
use vstd::prelude::*;

verus! {
    pub fn permission_to_scan_explicit_scope(owners: Option<usize>) {
        let empty = permits_discovery(Some(0));
        let unscoped = permits_discovery(None);
        let single = permits_discovery(Some(1));
        assert(!empty && unscoped && single); // checks pickup_has_scope with pending_interrupt_pickup_client::permission_to_scan_explicit_scope in pending_interrupt_pickup::scoped_pickup_and_full_page_cursor_keep_literal_boundaries
        let scan = permits_discovery(owners);
        if let Some(count) = owners { assert(scan == (count > 0)); }
    }

    pub fn last_requested_row_is_the_cursor(emitted: usize, limit: u16) {
        let first = writes_cursor(0, 1);
        let before = writes_cursor(0, 2);
        let full = writes_cursor(1, 2);
        let over = writes_cursor(2, 2);
        let none = writes_cursor(0, 0);
        assert(first && !before && full && !over && !none); // checks pickup_cursor_row with pending_interrupt_pickup_client::last_requested_row_is_the_cursor in pending_interrupt_pickup::scoped_pickup_and_full_page_cursor_keep_literal_boundaries
        let selected = writes_cursor(emitted, limit);
        assert(selected ==> emitted < limit as int);
    }

    pub fn query_keeps_scope_cursor_deadlines_and_signed_limit(now: &str) {
        let scoped = plan(Some(5u64), Some((10u64, 11u64)), u16::MAX, now);
        let unscoped = plan::<u64, (u64, u64)>(None, None, 0, now);
        assert(scoped.owners == Some(5) && scoped.after == Some((10, 11)) && scoped.limit == 65535 && scoped.queue_live_after@ == now@ && scoped.lease_expired_at@ == now@ && unscoped.owners.is_none() && unscoped.after.is_none() && unscoped.limit == 0); // checks pickup_query_plan with pending_interrupt_pickup_client::query_keeps_scope_cursor_deadlines_and_signed_limit in pending_interrupt_pickup::pickup_query_reuses_the_input_coordinates
    }

    pub fn only_two_successful_observations_supply_the_original_pair(
        command: Result<u64, u8>, lane: Option<Result<u16, u8>>,
    ) {
        let both = checked_pair(Ok::<u64, u8>(91), Some(Ok::<u16, u8>(17)));
        let bad_command = checked_pair(Err::<u64, u8>(3), Some(Ok::<u16, u8>(17)));
        let bad_lane = checked_pair(Ok::<u64, u8>(91), Some(Err::<u16, u8>(4)));
        let absent_lane = checked_pair(Ok::<u64, u8>(91), None::<Result<u16, u8>>);
        let neither = checked_pair(Err::<u64, u8>(3), None::<Result<u16, u8>>);
        let observed = checked_pair(command, lane);
        let ghost observed_is_exact = match observed {
            Some((kept_command, kept_lane)) =>
                command == Ok(kept_command) && lane == Some(Ok(kept_lane)),
            None => command.is_err() || lane.is_none() || (lane matches Some(Err(_))),
        };
        assert(both == Some((91, 17)) && bad_command.is_none() && bad_lane.is_none() && absent_lane.is_none() && neither.is_none() && observed_is_exact); // checks pickup_checked_pair with pending_interrupt_pickup_client::only_two_successful_observations_supply_the_original_pair in pending_interrupt_pickup::only_the_original_successful_command_and_lane_are_paired
    }

    pub fn index_covers_only_queued_interrupts() {
        let pending = pending_interrupts();
        assert(pending.status.0@ == "status"@ && pending.status.1@ == "queued"@ && pending.command.0@ == "record.receipt.envelope.command.type"@ && pending.command.1@ == "interrupt"@); // checks pending_interrupt_rows_rule with pending_interrupt_pickup_client::index_covers_only_queued_interrupts in pending_interrupt_pickup::pending_index_covers_only_queued_interrupts
    }
}
