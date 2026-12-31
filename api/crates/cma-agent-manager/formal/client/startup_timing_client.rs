use cma_agent_manager::{
    startup_phase_advances, startup_phase_drop, startup_phase_item_count, startup_phase_label,
    startup_scope_warns,
};
use vstd::prelude::*;

verus! {

pub fn check_item_count(count: Option<usize>) {
    let fields = startup_phase_item_count(count);
    let absent = startup_phase_item_count(None);
    let zero = startup_phase_item_count(Some(0));
    let known = startup_phase_item_count(Some(17));
    assert(fields.0 == count.unwrap_or(0) && fields.1 == count.is_some() && absent == (0usize, false) && zero == (0usize, true) && known == (17usize, true)); // checks phase_item_count_rule as phase_item_count_rule with startup_timing_client::check_item_count in startup_timing_boundary::scope_and_cancellation_are_logged_once_without_payload
}

pub fn check_scope_warning(mode: &str, origin_enabled: bool) {
    let warning = startup_scope_warns(mode, origin_enabled);
    let disabled_qualified = startup_scope_warns("disabled", true);
    let disabled_no_origin = startup_scope_warns("disabled", false);
    let canary = startup_scope_warns("canary", true);
    proof {
        reveal_strlit("disabled");
        reveal_strlit("canary");
    }
    assert(warning == (origin_enabled && mode@ == "disabled"@)); // checks scope_warning_rule as scope_warning_rule with startup_timing_client::check_scope_warning in startup_timing_boundary::scope_and_cancellation_are_logged_once_without_payload
    assert(disabled_qualified && !disabled_no_origin && !canary);
}

pub fn check_phase_advances(outcome: &str) {
    let progress = startup_phase_advances(outcome);
    let success = startup_phase_advances("ok");
    let error = startup_phase_advances("error");
    proof {
        reveal_strlit("ok");
        reveal_strlit("error");
    }
    assert(progress == (outcome@ == "ok"@)); // checks phase_progress_rule as phase_progress_rule with startup_timing_client::check_phase_advances in startup_timing_boundary::progress_scope_extends_only_its_own_deadline
    assert(success && !error);
}

pub fn check_phase_drop(finished: bool) {
    let actual = startup_phase_drop(finished);
    let dropped = startup_phase_drop(false);
    let complete = startup_phase_drop(true);
    let ghost expected = match actual {
        Some(label) => !finished && label@ == "cancelled"@,
        None => finished,
    };
    assert(expected); // checks phase_drop_rule as phase_drop_rule with startup_timing_client::check_phase_drop in startup_timing_boundary::scope_and_cancellation_are_logged_once_without_payload
    assert(dropped is Some && dropped->0@ == "cancelled"@ && complete.is_none());
}

pub fn check_phase_completion(success: bool) {
    let actual = startup_phase_label(success);
    let passed = startup_phase_label(true);
    let refused = startup_phase_label(false);
    assert(actual@ == if success { "ok"@ } else { "error"@ }); // checks phase_completion_rule as phase_completion_rule with startup_timing_client::check_phase_completion in startup_timing_boundary::observations_keep_results_and_count_only_success
    assert(passed@ == "ok"@ && refused@ == "error"@);
}
}
