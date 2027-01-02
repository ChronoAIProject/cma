use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use layer2_core::sandbox::runtime_history_rules::*;
use vstd::prelude::*;

verus! {

fn a_recorded_interruption_needs_time_and_memory() {
    let epoch = interruption_record_valid(Some(0), 1);
    let missing = interruption_record_valid(None, 1);
    let empty = interruption_record_valid(Some(42), 0);
    assert(epoch && !missing && !empty); // checks interruption_record_rule with runtime_history_client::a_recorded_interruption_needs_time_and_memory in runtime_history::interruption_uses_the_exact_parsed_time_and_memory_limit
}

fn retained_provider_versions_match_byte_length_and_control_characters(value: &str) {
    use vstd::string::StringSliceAdditionalSpecFns;
    let valid = retained_resource_version_valid(value);
    let ghost acceptable = value@.len() > 0 && value.spec_bytes().len() <= 512
        && !(exists |index: int| 0 <= index < value@.len()
            && cma_sandbox_domain::home_recovery::control_character(#[trigger] value@[index]));
    assert(valid == acceptable); // checks retained_resource_version_rule with runtime_history_client::retained_provider_versions_match_byte_length_and_control_characters in runtime_history::provider_version_does_not_trim_or_accept_control_characters
}

fn either_recorded_terminal_stamp_settles_the_request(timestamp: &str) {
    let open = runtime_update_terminal(None, None);
    let completed = runtime_update_terminal(Some(timestamp), None);
    let failed = runtime_update_terminal(None, Some(timestamp));
    assert(!open && completed && failed); // checks runtime_update_terminal_rule with runtime_history_client::either_recorded_terminal_stamp_settles_the_request in runtime_history::either_terminal_stamp_settles_a_runtime_update
}

fn original_marker_alone_allows_a_parked_failure_to_settle(facts: LegacySettledUpdate) {
    let actual = legacy_settled_update(facts);
    let ghost expected = facts.rollback_settled && !facts.has_operation && facts.started
        && facts.has_failure && !facts.has_retained_transition
        && (facts.status is Active || facts.status is Paused);
    assert(actual == expected); // checks legacy_settled_update_rule with runtime_history_client::original_marker_alone_allows_a_parked_failure_to_settle in runtime_history::legacy_rollback_requires_every_retained_condition
}

fn only_a_started_numbered_revive_can_name_failed_allocation(fence: u64) {
    let old = failed_revive_candidate(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, fence);
    let wrong = failed_revive_candidate(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 1);
    let rolled_back = failed_revive_candidate(MajorOpKind::ReviveSandbox, OpExecPhase::FencingRollback, 1);
    assert(old == (fence > 0) && !wrong && !rolled_back); // checks failed_revive_candidate_rule with runtime_history_client::only_a_started_numbered_revive_can_name_failed_allocation in runtime_history::failed_allocation_needs_the_original_revive_fence
}

fn the_deadline_matches_only_the_original_checked_clock() {
    let exact = failed_revive_deadline_matches(Some(12), 27, 12_027);
    let later = failed_revive_deadline_matches(Some(12), 27, 12_028);
    let missing = failed_revive_deadline_matches(None, 27, 12_027);
    let overflow = failed_revive_deadline_matches(Some(1), i64::MAX as u128, i64::MAX);
    assert(exact && !later && !missing && !overflow); // checks failed_revive_deadline_rule with runtime_history_client::the_deadline_matches_only_the_original_checked_clock in runtime_history::failed_allocation_deadline_keeps_exact_signed_milliseconds
}

}
