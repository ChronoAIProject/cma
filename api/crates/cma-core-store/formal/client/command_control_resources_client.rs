use cma_core_store::command_control_resources::rules::{control_row, lookup, Lookup, Row};
use vstd::prelude::*;

verus! {
    fn check_retained(observed: Option<(bool, u64)>) {
        let exhausted = control_row::<u64>(None);
        assert(exhausted == Row::Missing); // checks control_row_rule with command_control_resources_client::check_retained in command_control_resources::reads_target_rows_in_order_and_distinguishes_empty_from_exhaustion
        let empty = control_row(Some((true, 42u64)));
        assert(empty == Row::Empty);
        let present = control_row(Some((false, 42u64)));
        assert(present == Row::Present(42u64));
        if let Row::Present(value) = control_row(observed) { assert(observed == Some((false, value))); }
    }

    fn check_lookup(target: Option<u64>) {
        let absent = lookup::<u64>(None);
        assert(absent == Lookup::ResourceOnly); // checks control_lookup_rule with command_control_resources_client::check_lookup in command_control_resources::non_targeted_read_leaves_command_rows_unread
        let exact = lookup(Some(42u64));
        assert(exact == Lookup::WithControl(42u64));
        if let Lookup::WithControl(value) = lookup(target) { assert(target == Some(value)); }
    }
}
