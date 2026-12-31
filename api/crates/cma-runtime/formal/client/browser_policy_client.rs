use cma_runtime::browser_policy::*;
use cma_runtime::enforcement::same_bytes;
use vstd::prelude::*;

verus! {

pub fn check_browser_runtime(sandbox: &[u8], expected_sandbox: &[u8], generation: u64, expected_generation: u64, boot: &[u8], expected_boot: &[u8]) {
    let matches = browser_runtime_matches(sandbox, expected_sandbox, generation, expected_generation, boot, expected_boot);
    let exact = browser_runtime_matches(&[], &[], 7, 7, &[], &[]);
    let stale = browser_runtime_matches(&[], &[], 6, 7, &[], &[]);
    let ghost same_identity = generation == expected_generation
        && same_bytes(sandbox@, expected_sandbox@) && same_bytes(boot@, expected_boot@);
    assert(exact && !stale && (matches ==> same_identity)); // checks browser_runtime_rule with browser_policy_client::check_browser_runtime in browser_policy::runtime_identity_uses_both_names_and_generation
}

pub fn check_browser_launch(agent_present: bool, active_browsers: usize) {
    let decision = browser_launch(agent_present, active_browsers);
    let missing = browser_launch(false, 1);
    let full = browser_launch(true, 1);
    let free = browser_launch(true, 0);
    assert(missing is AgentAbsent && full is Capacity && free is Start && (decision is Start ==> agent_present && active_browsers == 0)); // checks browser_launch_rule with browser_policy_client::check_browser_launch in browser_policy::absent_agent_is_refused_before_capacity
}

pub fn check_browser_eviction(transport_closed: bool, disable: bool, completed: bool) {
    let remove = browser_evict(transport_closed, disable, completed);
    let closed = browser_evict(true, false, false);
    let disabled = browser_evict(false, true, true);
    let failed = browser_evict(false, true, false);
    assert(closed && disabled && !failed && (remove ==> transport_closed || (disable && completed))); // checks browser_eviction_rule with browser_policy_client::check_browser_eviction in browser_policy::only_closed_or_successfully_disabled_mediators_are_evicted
}

pub fn check_browser_start(enable: bool, has_instance: bool) {
    let start = browser_needs_start(enable, has_instance);
    let first = browser_needs_start(true, false);
    let existing = browser_needs_start(true, true);
    let status = browser_needs_start(false, false);
    assert(first && !existing && !status && (start ==> enable && !has_instance)); // checks browser_start_rule with browser_policy_client::check_browser_start in browser_policy::enable_starts_only_without_an_instance
}

}
