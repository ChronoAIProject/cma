use cma_ops::expiry_supervision_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_expiry_supervision_timing() {
    let timing = expiry_supervision_timing();
    assert(timing.tick_seconds == 5 && timing.drain_seconds == 3 && timing.burst_attempts == 20); // checks expiry_supervision_timing_rule as expiry_supervision_timing_rule with expiry_supervision_client::check_expiry_supervision_timing in expiry_supervision_boundary::expiry_scheduler_keeps_one_child_and_timing
}

pub fn check_expiry_pending_work() {
    let idle = expiry_pending_work(0);
    let running = expiry_pending_work(1);
    assert(idle.spawn_child && !idle.join_child && idle.phase@ == "idle_scan"@ && !running.spawn_child && running.join_child && running.phase@ == "reconciliation"@); // checks expiry_pending_work_rule as expiry_pending_work_rule with expiry_supervision_client::check_expiry_pending_work in expiry_supervision_boundary::expiry_scheduler_keeps_one_child_and_timing
}

pub fn check_expiry_supervision_stop() {
    let changed = expiry_supervision_stop(Some(false));
    let stopped = expiry_supervision_stop(Some(true));
    let closed = expiry_supervision_stop(None);
    assert(!changed && stopped && closed); // checks expiry_supervision_stop_rule as expiry_supervision_stop_rule with expiry_supervision_client::check_expiry_supervision_stop in expiry_supervision_boundary::expiry_shutdown_checks_signal_and_channel_closure
}

pub fn check_expiry_supervision_report() {
    let inventory = expiry_supervision_report(ExpiryObservation::Inventory(Err(())));
    let attempted = expiry_supervision_report(ExpiryObservation::Reconciliation(Ok(true)));
    let idle = expiry_supervision_report(ExpiryObservation::Reconciliation(Ok(false)));
    let failed = expiry_supervision_report(ExpiryObservation::Reconciliation(Err(())));
    assert(inventory.continue_burst && expiry_metric_is(inventory, "orphan_inventory", "error") && attempted.continue_burst && expiry_metric_is(attempted, "execution", "attempted") && !idle.continue_burst && expiry_metric_is(idle, "execution", "idle") && !failed.continue_burst && expiry_metric_is(failed, "execution", "error")); // checks expiry_supervision_report_rule as expiry_supervision_report_rule with expiry_supervision_client::check_expiry_supervision_report in expiry_supervision_boundary::expiry_reports_keep_inventory_failure_and_stop_on_idle
}

pub fn check_expiry_child_warning() {
    let child_exited = expiry_child_warning(Some(Err(7u8)));
    let child_returned = expiry_child_warning::<u8>(Some(Ok(())));
    let no_child = expiry_child_warning::<u8>(None);
    assert((child_exited matches Some(message) && message@ == "home backup expiry child terminated; durable authority is retained"@) && child_returned is None && no_child is None); // checks expiry_child_warning_rule as expiry_child_warning_rule with expiry_supervision_client::check_expiry_child_warning in expiry_supervision_boundary::expiry_child_warning_requires_abnormal_completion
}

pub fn check_expiry_stop_children() {
    let timed_out = expiry_stop_children(Err(7u8));
    let drained = expiry_stop_children::<u8>(Ok(()));
    assert(timed_out && !drained); // checks expiry_stop_children_rule as expiry_stop_children_rule with expiry_supervision_client::check_expiry_stop_children in expiry_supervision_boundary::expiry_drain_aborts_only_after_timeout
}

}
