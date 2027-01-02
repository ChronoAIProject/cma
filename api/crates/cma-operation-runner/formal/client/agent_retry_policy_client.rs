use cma_operation_runner::fenced_timeout::agent_retry_policy_rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn retry_backoff_retains_configured_minimum_and_cap() {
    let base = 30 * RETRY_SECOND_NS;
    let early = work_retry_backoff(base, 0);
    let capped = work_retry_backoff(base, 4);
    let long_base = work_retry_backoff(600 * RETRY_SECOND_NS, u32::MAX);
    let saturated = work_retry_backoff(u128::MAX, 4);
    assert(early == base && capped == 300 * RETRY_SECOND_NS && long_base == 600 * RETRY_SECOND_NS && saturated == u128::MAX); // checks work_retry_backoff_result with agent_retry_policy_client::retry_backoff_retains_configured_minimum_and_cap in agent_retry_policy::keeps_the_first_delay_and_caps_with_the_configured_floor
}

fn maintenance_parks_only_at_its_budget() {
    let base = RETRY_SECOND_NS;
    let early = work_retry_pacing(true, true, 2, base);
    let parked = work_retry_pacing(true, true, 3, base);
    let ordinary = work_retry_pacing(true, false, 3, base);
    let ordinary_parked = work_retry_pacing(true, false, 12, base);
    let interactive = work_retry_pacing(false, true, 2, base);
    assert(!early.parked && early.delay_ns == 4 * RETRY_SECOND_NS
        && !ordinary.parked && ordinary.delay_ns == 8 * RETRY_SECOND_NS
        && !interactive.parked && interactive.delay_ns == base);
    assert(parked.parked && parked.delay_ns == RETRY_PROBE_NS && ordinary_parked.parked && ordinary_parked.delay_ns == RETRY_PROBE_NS); // checks work_retry_pacing_result with agent_retry_policy_client::maintenance_parks_only_at_its_budget in agent_retry_policy::parks_maintenance_at_exact_external_and_ordinary_budgets
}

fn agent_holds_keep_the_slower_delay() {
    proof { reveal_strlit("ledger"); reveal_strlit("startup"); reveal_strlit("ordinary"); }
    let base = RETRY_SECOND_NS;
    let hold = agent_retry_pacing(AgentStatus::Ready, "ledger", ["ledger", "startup"], false, true, 3, base);
    let deleting = agent_retry_pacing(AgentStatus::Deleting, "ordinary", ["ledger", "startup"], false, false, 3, base);
    let stopping = agent_retry_pacing(AgentStatus::Stopping, "ordinary", ["ledger", "startup"], false, false, 3, base);
    let parked = agent_retry_pacing(AgentStatus::Deleting, "ordinary", ["ledger", "startup"], true, true, 3, base);
    assert(!deleting.parked && deleting.delay_ns == 8 * RETRY_SECOND_NS && !stopping.parked && stopping.delay_ns == base && !hold.parked && hold.delay_ns == 240 * RETRY_SECOND_NS && parked.parked && parked.delay_ns == RETRY_PROBE_NS); // checks agent_retry_pacing_result with agent_retry_policy_client::agent_holds_keep_the_slower_delay in agent_retry_policy::keeps_runtime_and_delete_floors_with_both_policy_settings
}

fn cleanup_errors_keep_exact_classes() {
    proof {
        reveal_strlit("bound runtime process was replaced; durable recovery is pending");
        reveal_strlit("retiring native runtime process was replaced");
        reveal_strlit("retiring native runtime process was replaced.");
    }
    let stale = cleanup_failure_action(CleanupFailureObservation::StaleFence);
    let startup = cleanup_failure_action(CleanupFailureObservation::StartupHold);
    let ledger = cleanup_failure_action(CleanupFailureObservation::LedgerHold);
    let bound = cleanup_failure_action(CleanupFailureObservation::Unavailable(
        "bound runtime process was replaced; durable recovery is pending",
    ));
    let retired = cleanup_failure_action(CleanupFailureObservation::Unavailable(
        "retiring native runtime process was replaced",
    ));
    let changed = cleanup_failure_action(CleanupFailureObservation::Unavailable(
        "retiring native runtime process was replaced.",
    ));
    let other = cleanup_failure_action(CleanupFailureObservation::Other);
    assert(stale is StaleFence && startup is StartupHold && ledger is LedgerHold);
    assert(bound is ExternalRetry && retired is ExternalRetry && changed is Retry && other is Retry); // checks cleanup_failure_action_result with agent_retry_policy_client::cleanup_errors_keep_exact_classes in agent_retry_policy::distinguishes_stale_runtime_holds_and_exact_replacement_diagnostics
}

}
