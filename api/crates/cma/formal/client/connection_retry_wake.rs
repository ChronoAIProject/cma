use maintenance_producer::wake_rule::{connection_retry_wake, elapsed_connection_retry};
use vstd::prelude::*;

verus! {
fn selects_the_existing_hold_end() {
    let absent = connection_retry_wake(false, 100, 160, None);
    let due = connection_retry_wake(true, 160, 160, None);
    let passed = connection_retry_wake(true, 161, 160, None);
    let later = connection_retry_wake(true, 159, 160, Some(161));
    let same = connection_retry_wake(true, 100, 160, Some(160));
    let earlier = connection_retry_wake(true, 100, 160, Some(159));
    let future = connection_retry_wake(true, 100, 160, None);
    assert(absent.is_none() && due.is_none() && passed.is_none() && later == Some(160)
        && same.is_none() && earlier.is_none() && future == Some(160)); // checks connection_retry_wake_rule with selects_the_existing_hold_end in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
}

fn consumes_only_the_current_timer() {
    let stale = elapsed_connection_retry(false, true);
    let no_demand = elapsed_connection_retry(true, false);
    let current = elapsed_connection_retry(true, true);
    assert(stale.is_none() && no_demand == Some(false)
        && current == Some(true)); // checks elapsed_connection_retry_rule with consumes_only_the_current_timer in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
}
}
