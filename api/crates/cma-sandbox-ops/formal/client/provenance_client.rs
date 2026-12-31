use cma_sandbox_ops::provenance_backfill_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_provenance_durable_rule(active: bool, progress: DurableProgress) {
    let action = provenance_durable(active, progress);
    assert(action is LegacyScan ==> progress is Inactive);
    let initial = provenance_durable(false, DurableProgress::Inactive);
    assert(initial is LegacyScan);
    let busy = provenance_durable(true, DurableProgress::Busy);
    assert(match busy { BackfillAction::Durable { wait_seconds } => wait_seconds == 5, _ => false });
    let lost = provenance_durable(true, DurableProgress::Inactive);
    assert(lost is LostActivation); // checks provenance_durable_rule with provenance_client::check_provenance_durable_rule in provenance_backfill::provenance_durable_rule
}
pub fn check_provenance_cursor_prefix_rule(previous: &[u8], next: &[u8]) {
    let prefix = provenance_cursor_prefix(previous, next);
    assert(prefix <= previous.len() && prefix <= next.len());
    let first = &[b'a', b'b'];
    let second = &[b'a', b'c'];
    assert(first@[0] == second@[0] && first@[1] != second@[1]);
    let shared = provenance_cursor_prefix(first, second);
    assert(shared == 1); // checks provenance_cursor_prefix_rule with provenance_client::check_provenance_cursor_prefix_rule in provenance_backfill::provenance_cursor_prefix_rule
}
pub fn check_provenance_cursor_order_rule() {
    let low = &[b'a'];
    let high = &[b'b'];
    let same = &[b'a'];
    assert(low@[0] < high@[0] && low@[0] == same@[0]);
    let ordered = provenance_cursor_advances(low, high);
    assert(ordered);
    let repeated = provenance_cursor_advances(low, same);
    assert(!repeated); // checks provenance_cursor_order_rule with provenance_client::check_provenance_cursor_order_rule in provenance_backfill::provenance_cursor_order_rule
    let decreasing = provenance_cursor_advances(high, low);
    assert(!decreasing);
}
pub fn check_provenance_page_rule(previous: Option<&[u8]>, next: Option<&[u8]>, last: Option<&[u8]>) {
    let action = provenance_page(previous, next, last);
    assert(action is Advance ==> next.is_some() && last.is_some() && next.unwrap()@ =~= last.unwrap()@);
    let beginning = provenance_page(None, Some(b"a"), Some(b"a"));
    assert(beginning is Advance);
    let repeated = provenance_page(Some(b"a"), Some(b"a"), Some(b"a"));
    assert(repeated is Retry); // checks provenance_page_rule with provenance_client::check_provenance_page_rule in provenance_backfill::provenance_page_rule
    let exhausted = provenance_page(Some(b"a"), None, Some(b"a"));
    assert(exhausted is Restart);
}
pub fn check_provenance_item_rule(outcome: Result<Option<bool>, ()>) {
    let counts = provenance_item(outcome);
    assert(outcome == Ok(None) ==> counts.is_none());
    let recorded = provenance_item(Ok(Some(true)));
    assert(recorded == Some((1u16, 0u16)));
    let refused = provenance_item(Err(()));
    assert(refused == Some((0u16, 1u16))); // checks provenance_item_rule with provenance_client::check_provenance_item_rule in provenance_backfill::provenance_item_rule
}

pub fn check_provenance_worker_timing_rule() {
    let timing = provenance_worker_timing();
    assert(timing.startup_delay_seconds == 30); // checks provenance_worker_timing_rule with provenance_client::check_provenance_worker_timing_rule in provenance_backfill::worker_launch_keeps_startup_clear_and_cancels_io
    assert(timing.io_timeout_seconds == 15);
    assert(timing.scan_delay_millis == 0);
    assert(timing.item_delay_millis == 250);
}
}
