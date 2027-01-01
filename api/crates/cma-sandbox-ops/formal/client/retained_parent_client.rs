use cma_sandbox_ops::agent_worker::retained_parent_rules::{
    retained_parent_defers_reconnect, retained_retry_due, RetainedRetryRead,
};
use vstd::prelude::*;

verus! {

pub fn check_retained_parent_deferral_rule() {
    let skipped = retained_parent_defers_reconnect(false, false);
    let waiting = retained_parent_defers_reconnect(true, false);
    let ready = retained_parent_defers_reconnect(true, true);
    let legacy_ready = retained_parent_defers_reconnect(false, true);
    assert(waiting && !skipped && !ready && !legacy_ready); // checks retained_parent_deferral_rule with check_retained_parent_deferral_rule in retained_connection::retained_parent_pacing_defers_only_the_enabled_unready_parent
}

pub fn check_retained_retry_due_rule() {
    let due = retained_retry_due(RetainedRetryRead::Due(41u64));
    let held = retained_retry_due::<u64>(RetainedRetryRead::Held);
    let superseded = retained_retry_due::<u64>(RetainedRetryRead::Superseded);
    assert(due == Some(41u64) && held is None && superseded is None); // checks retained_retry_due_rule with check_retained_retry_due_rule in retained_connection::retained_retry_keeps_parent_refusal_before_the_claim
}

}
