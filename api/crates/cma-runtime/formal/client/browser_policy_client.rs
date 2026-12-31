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

pub fn check_browser_reply_remaining(buffered: u64) {
    let remaining = browser_reply_remaining(buffered);
    let room = browser_reply_remaining(359_999);
    let full = browser_reply_remaining(360_000);
    let over = browser_reply_remaining(360_001);
    assert(room == 1 && full == 0 && over == 0 && (buffered <= 360_000 ==> remaining as int + buffered as int == 360_000)); // checks browser_reply_remaining_rule with browser_policy_client::check_browser_reply_remaining in browser_policy::mediator_limit_saturates_at_the_exact_cap
}

pub fn check_browser_reply(expected: u64, actual: u64) {
    let reply = browser_reply(expected, actual);
    let exact = browser_reply(7, 7);
    let older = browser_reply(7, 6);
    let future = browser_reply(7, 8);
    assert(exact is Current && older is IgnoreOlder && future is Refuse && (reply is Current ==> actual == expected)); // checks browser_reply_rule with browser_policy_client::check_browser_reply in browser_policy::only_current_mediator_reply_is_used
}

pub fn check_browser_mediator_code(error: &[u8]) {
    let mapped = browser_mediator_code(error);
    let alias = b"browser_operation_unknown".as_slice();
    let code = browser_mediator_code(alias);
    proof! {
        assert(alias@ =~= b"browser_operation_unknown"@);
        assert(same_bytes(alias@, b"browser_operation_unknown"@));
    }
    assert(code == "browser_control_conflict" && (same_bytes(error@, b"browser_identity"@) ==> mapped == "browser_identity")); // checks browser_mediator_code_rule with browser_policy_client::check_browser_mediator_code in browser_policy::mediator_errors_have_fixed_public_codes
}

}
