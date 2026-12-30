use cma_operation_runner::fenced_timeout::restart_agent_rules::{restart_custody, restart_timer, CustodyLoss, RestartCustodyAction, RestartTimer};
use vstd::prelude::*;

verus! {

pub fn restart_timer_keeps_cutoff_at_equality(remaining_ms: u64, open_timeout_ns: u128) {
    let timer = restart_timer(remaining_ms, open_timeout_ns);
    let ghost cutoff_ns = remaining_ms as int * 1_000_000;
    let ghost exact = match timer {
        RestartTimer::ExecutionCutoff { remaining_ms: selected } =>
            selected == remaining_ms && cutoff_ns <= open_timeout_ns as int,
        RestartTimer::OpenTimeout => (open_timeout_ns as int) < cutoff_ns,
    };
    let before = restart_timer(7, 6_999_999);
    let equal = restart_timer(7, 7_000_000);
    let after = restart_timer(7, 7_000_001);
    assert(exact && equal == RestartTimer::ExecutionCutoff { remaining_ms: 7 }); // checks restart_timer_result with restart_agent_client::restart_timer_keeps_cutoff_at_equality in fenced_timeout::restart_agent::restart_timeout_keeps_submillisecond_precision_and_cutoff_ties
    assert(before is OpenTimeout);
    assert(after == RestartTimer::ExecutionCutoff { remaining_ms: 7 });
    let zero = restart_timer(0, 0);
    assert(zero == RestartTimer::ExecutionCutoff { remaining_ms: 0 });
}

pub fn only_a_reached_cutoff_routes_custody_loss_to_rollback(
    loss: CustodyLoss,
    now_ms: i64,
    cutoff_ms: i64,
) {
    let action = restart_custody(loss, now_ms, cutoff_ms);
    let ghost exact = match action {
        RestartCustodyAction::Rollback => cutoff_ms <= now_ms,
        RestartCustodyAction::StaleFence => now_ms < cutoff_ms && loss is Withdrawn,
        RestartCustodyAction::Retry => now_ms < cutoff_ms && loss is Expired,
    };
    let before_withdrawn = restart_custody(CustodyLoss::Withdrawn, 9, 10);
    let before_expired = restart_custody(CustodyLoss::Expired, 9, 10);
    let tie_withdrawn = restart_custody(CustodyLoss::Withdrawn, 10, 10);
    let tie_expired = restart_custody(CustodyLoss::Expired, 10, 10);
    assert(exact && before_withdrawn is StaleFence); // checks restart_custody_result with restart_agent_client::only_a_reached_cutoff_routes_custody_loss_to_rollback in fenced_timeout::restart_agent::restart_watch_uses_the_original_cutoff_before_routing_custody_loss
    assert(before_expired is Retry);
    assert(tie_withdrawn is Rollback);
    assert(tie_expired is Rollback);
}

}
