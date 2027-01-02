#[path = "retained_wake_completion.rs"]
mod retained_wake_completion;

use maintenance_producer::wake_rule::{connection_retry_wake, elapsed_connection_retry, ConnectionRetryWake};
use vstd::prelude::*;

verus! {
fn selects_the_existing_hold_end() {
    let absent = connection_retry_wake(false, 100, 160, 160, None);
    let due = connection_retry_wake(true, 160, 160, 160, None);
    let equality = connection_retry_wake(true, 159, 160, 160, Some(160));
    let crossed = connection_retry_wake(true, 159, 161, 160, Some(170));
    let later = connection_retry_wake(true, 100, 159, 160, Some(161));
    let same = connection_retry_wake(true, 100, 100, 160, Some(160));
    let earlier = connection_retry_wake(true, 100, 100, 160, Some(159));
    let expired_timer = connection_retry_wake(true, 101, 101, 160, Some(100));
    let due_timer = connection_retry_wake(true, 101, 101, 160, Some(101));
    let run_after_demand_ttl = connection_retry_wake(true, 100, 101, 400, None);
    assert(absent is None && due is None && equality == ConnectionRetryWake::Request(true) && crossed == ConnectionRetryWake::Request(false) && later == ConnectionRetryWake::Arm(160) && same is None && earlier is None && expired_timer == ConnectionRetryWake::Arm(160) && due_timer == ConnectionRetryWake::Arm(160) && run_after_demand_ttl == ConnectionRetryWake::Arm(400)); // checks connection_retry_wake_rule with selects_the_existing_hold_end in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
}

fn consumes_only_the_current_timer() {
    let stale = elapsed_connection_retry(false, true);
    let no_demand = elapsed_connection_retry(true, false);
    let current = elapsed_connection_retry(true, true);
    assert(stale.is_none() && no_demand == Some(false) && current == Some(true)); // checks elapsed_connection_retry_rule with consumes_only_the_current_timer in sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
}
}
