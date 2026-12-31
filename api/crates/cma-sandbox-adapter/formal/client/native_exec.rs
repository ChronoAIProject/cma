use cma_sandbox_adapter::runtime_exec_policy::*;
use vstd::prelude::*;

verus! {

pub fn relay_accepts_only_the_actual_matching_prefix() {
    let partial = relay_accepts_prefix(&[67, 77], &[67, 77, 65]);
    let exact = relay_accepts_prefix(&[67, 77, 65], &[67, 77, 65]);
    let empty = relay_accepts_prefix(&[], &[67, 77, 65]);
    let different = relay_accepts_prefix(&[67, 79], &[67, 77, 65]);
    let oversized = relay_accepts_prefix(&[67, 77, 65, 10], &[67, 77, 65]);
    assert(partial && exact && !empty && !different && !oversized); // checks relay_accepts_prefix_rule with native_exec::relay_accepts_only_the_actual_matching_prefix in native_exec::relay_keeps_payload_after_the_exact_marker
}

pub fn relay_terminal_status_requires_exact_success() {
    proof { reveal_strlit("Success"); reveal_strlit("success"); }
    let valid = relay_success_status(Some("Success"));
    let wrong = relay_success_status(Some("success"));
    let absent = relay_success_status(None);
    assert(valid && !wrong && !absent); // checks relay_success_status_rule with native_exec::relay_terminal_status_requires_exact_success in native_exec::relay_status_requires_exact_success
}

pub fn only_an_unreadable_marker_allows_legacy() {
    let unreadable = relay_uses_legacy(RelayReadinessFailure::Unreadable);
    let invalid = relay_uses_legacy(RelayReadinessFailure::Invalid);
    assert(unreadable && !invalid); // checks relay_uses_legacy_rule with native_exec::only_an_unreadable_marker_allows_legacy in native_exec::relay_falls_back_only_on_unreadable_native
}

}
