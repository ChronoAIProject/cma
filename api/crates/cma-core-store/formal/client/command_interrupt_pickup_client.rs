use cma_core_store::command_interrupt_pickup::rules::*;
use vstd::prelude::*;

verus! {
    fn scope(owners: Option<usize>) {
        let unscoped = has_candidates(None);
        assert(unscoped); // checks pickup_scope_rule with command_interrupt_pickup_client::scope in command_interrupt_pickup::empty_owner_scope_refuses_without_calling_the_clock_or_database
        let empty = has_candidates(Some(0));
        assert(!empty);
        if has_candidates(owners) { assert(owners != Some(0usize)); }
    }

    fn page(scanned: usize, limit: u16) {
        let last = closes_page(3, 4);
        assert(last); // checks pickup_cursor_rule with command_interrupt_pickup_client::page in command_interrupt_pickup::pickup_returns_fallback_rows_and_uses_the_last_scanned_coordinate
        let first = closes_page(0, 4);
        assert(!first);
        let zero = closes_page(usize::MAX, 0);
        assert(!zero);
        if closes_page(scanned, limit) { assert(scanned as int + 1 == limit as int); }
    }

    fn retention(command: Option<u64>, lane: Option<u64>) {
        let exact = evidence(Some(7u64), Some(11u64));
        assert(exact == Some((7u64, 11u64))); // checks pickup_evidence_rule with command_interrupt_pickup_client::retention in command_interrupt_pickup::pickup_evidence_requires_both_the_command_and_lane
        let missing = evidence(None::<u64>, Some(11u64));
        assert(missing.is_none());
        if let Some((checked, retained)) = evidence(command, lane) {
            assert(command == Some(checked) && lane == Some(retained));
        }
    }
}
