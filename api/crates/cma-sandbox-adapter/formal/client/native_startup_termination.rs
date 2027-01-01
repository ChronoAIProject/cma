use cma_sandbox_adapter::startup_termination_policy::*;
use vstd::prelude::*;

verus! {

pub fn the_owned_pod_matches_both_original_fields() {
    proof { reveal_strlit("pod"); reveal_strlit("uid"); reveal_strlit("other"); }
    let original = startup_owned_pod_identity("pod", Some("uid"), "pod", "uid");
    let renamed = startup_owned_pod_identity("other", Some("uid"), "pod", "uid");
    let replaced = startup_owned_pod_identity("pod", Some("other"), "pod", "uid");
    let missing = startup_owned_pod_identity("pod", None, "pod", "uid");
    assert(original && !renamed && !replaced && !missing); // checks startup_owned_pod_rule with native_startup_termination::the_owned_pod_matches_both_original_fields in native_startup_termination::startup_identity_keeps_the_exact_pod_and_cold_name
}

pub fn only_the_live_ready_sandbox_exposes_binding() {
    let ready = startup_boot_can_bind(false, Some(true));
    let deleting = startup_boot_can_bind(true, Some(true));
    let pending = startup_boot_can_bind(false, Some(false));
    let missing = startup_boot_can_bind(false, None);
    assert(ready && !deleting && !pending && !missing); // checks startup_boot_binding_rule with native_startup_termination::only_the_live_ready_sandbox_exposes_binding in native_startup_termination::startup_boot_exposes_binding_only_for_live_ready_sandbox
}

pub fn the_cold_member_requires_the_exact_claim_name() {
    proof { reveal_strlit("claim"); reveal_strlit("warm"); }
    let cold = startup_cold_member("claim", "claim");
    let warm = startup_cold_member("warm", "claim");
    assert(cold && !warm); // checks startup_cold_member_rule with native_startup_termination::the_cold_member_requires_the_exact_claim_name in native_startup_termination::startup_identity_keeps_the_exact_pod_and_cold_name
}

pub fn ready_requires_the_exact_condition_and_status() {
    proof { reveal_strlit("Ready"); reveal_strlit("True"); reveal_strlit("False"); reveal_strlit("Other"); }
    let ready = startup_ready_condition("Ready", "True");
    let wrong_kind = startup_ready_condition("Other", "True");
    let wrong_value = startup_ready_condition("Ready", "False");
    assert(ready && !wrong_kind && !wrong_value); // checks startup_ready_condition_rule with native_startup_termination::ready_requires_the_exact_condition_and_status in native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
}

pub fn history_requires_a_live_running_ready_pod() {
    proof { reveal_strlit("Running"); reveal_strlit("Pending"); }
    let ready = startup_history_phase(false, Some("Running"), true);
    let deleting = startup_history_phase(true, Some("Running"), true);
    let pending = startup_history_phase(false, Some("Pending"), true);
    let not_ready = startup_history_phase(false, Some("Running"), false);
    assert(ready && !deleting && !pending && !not_ready); // checks startup_history_phase_rule with native_startup_termination::history_requires_a_live_running_ready_pod in native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
}

pub fn history_requires_the_recorded_restart_and_a_different_failed_process() {
    proof { reveal_strlit("current"); reveal_strlit("old"); reveal_strlit("other"); reveal_strlit(""); }
    let current = startup_history_binding(true, 2, Some(2), "current", Some("current"), Some("old"), 1);
    let changed_restart = startup_history_binding(true, 3, Some(2), "current", Some("current"), Some("old"), 1);
    let changed_process = startup_history_binding(true, 2, Some(2), "current", Some("other"), Some("old"), 1);
    let same_process = startup_history_binding(true, 2, Some(2), "current", Some("current"), Some("current"), 1);
    let empty = startup_history_binding(true, 2, Some(2), "current", Some("current"), Some(""), 1);
    let successful = startup_history_binding(true, 2, Some(2), "current", Some("current"), Some("old"), 0);
    assert(current && !changed_restart && !changed_process && !same_process && !empty && !successful); // checks startup_history_binding_rule with native_startup_termination::history_requires_the_recorded_restart_and_a_different_failed_process in native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
}

pub fn startup_history_cannot_overlap_or_name_the_future() {
    let chronological = startup_history_time(-1, 0, 1, Some(2));
    let equal = startup_history_time(1, 1, 1, Some(1));
    let negative_duration = startup_history_time(1, 0, 1, Some(2));
    let overlaps = startup_history_time(0, 2, 1, Some(3));
    let future = startup_history_time(0, 0, 2, Some(1));
    let missing = startup_history_time(0, 0, 1, None);
    assert(chronological && equal && !negative_duration && !overlaps && !future && !missing); // checks startup_history_time_rule with native_startup_termination::startup_history_cannot_overlap_or_name_the_future in native_startup_termination::startup_history_and_incarnation_require_current_container_evidence
}

pub fn startup_birth_accepts_equality_and_rejects_one_nanosecond_reversal() {
    let early = startup_birth_order(-1, 0);
    let equal = startup_birth_order(1_000_000_002, 1_000_000_002);
    let reversed = startup_birth_order(1_000_000_003, 1_000_000_002);
    assert(early && equal && !reversed); // checks startup_birth_order_rule with native_startup_termination::startup_birth_accepts_equality_and_rejects_one_nanosecond_reversal in native_startup_termination::startup_time_checks_keep_full_precision
}

pub fn startup_history_samples_now_only_after_a_nonoverlapping_finish() {
    let equal = startup_history_can_sample(2, 2);
    let early = startup_history_can_sample(1, 2);
    let late = startup_history_can_sample(3, 2);
    assert(equal && early && !late); // checks startup_history_can_sample_rule with native_startup_termination::startup_history_samples_now_only_after_a_nonoverlapping_finish in native_startup_termination::startup_time_checks_keep_full_precision
}

pub fn current_exit_wins_and_old_exit_requires_crash_loop() {
    proof { reveal_strlit("CrashLoopBackOff"); reveal_strlit("Pending"); }
    let current = startup_prior_or_current(Some(&1u8), Some(&2u8), Some("CrashLoopBackOff"));
    let prior = startup_prior_or_current(None, Some(&2u8), Some("CrashLoopBackOff"));
    let pending = startup_prior_or_current(None, Some(&2u8), Some("Pending"));
    assert(current == Some(&1u8) && prior == Some(&2u8) && pending == None); // checks startup_prior_or_current_rule with native_startup_termination::current_exit_wins_and_old_exit_requires_crash_loop in native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
}

pub fn exhausted_attempts_require_failed_evidence_at_the_exact_limit() {
    proof { reveal_strlit("process"); reveal_strlit(""); }
    let exact = startup_exhaustion_count(false, false, 2, 3, true, "process");
    let below = startup_exhaustion_count(false, false, 1, 3, true, "process");
    let negative = startup_exhaustion_count(false, false, -1, 0, true, "process");
    let success = startup_exhaustion_count(false, false, 2, 3, false, "process");
    let missing_id = startup_exhaustion_count(false, false, 2, 3, true, "");
    let deleting = startup_exhaustion_count(true, false, 2, 3, true, "process");
    let ready = startup_exhaustion_count(false, true, 2, 3, true, "process");
    assert(exact == Some(3) && below == None && negative == None && success == None && missing_id == None && deleting.is_none() && ready.is_none()); // checks startup_exhaustion_rule with native_startup_termination::exhausted_attempts_require_failed_evidence_at_the_exact_limit in native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
}

pub fn deleting_and_ready_veto_cold_startup_exhaustion() {
    let live = startup_exhaustion_eligible(false, None);
    let deleting = startup_exhaustion_eligible(true, None);
    let ready = startup_exhaustion_eligible(false, Some(true));
    let unready = startup_exhaustion_eligible(false, Some(false));
    assert(live && !deleting && !ready && unready); // checks startup_exhaustion_eligible_rule with native_startup_termination::deleting_and_ready_veto_cold_startup_exhaustion in native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
}

pub fn explicit_oom_precedes_signal_and_still_counts_at_zero_exit() {
    proof { reveal_strlit("OOMKilled"); reveal_strlit("Error"); }
    let oom = startup_failure_class(Some("OOMKilled"), Some(9), 0);
    let signaled = startup_failure_class(Some("Error"), Some(9), 2);
    let ordinary = startup_failure_class(None, Some(0), 2);
    let clean = startup_failure_class(None, None, 0);
    assert(oom.0 && oom.1 == StartupFailureRoute::OutOfMemory && signaled.0 && signaled.1 == StartupFailureRoute::Terminated && ordinary.0 && ordinary.1 == StartupFailureRoute::ExitedBeforeServing && !clean.0); // checks startup_failure_class_rule with native_startup_termination::explicit_oom_precedes_signal_and_still_counts_at_zero_exit in native_startup_termination::startup_budget_counts_only_qualified_failed_attempts
}

pub fn startup_ready_can_appear_anywhere_in_the_provider_list() {
    proof {
        reveal_strlit("Ready"); reveal_strlit("PodScheduled");
        reveal_strlit("True"); reveal_strlit("False");
    }
    let first = startup_has_ready_condition(&[("Ready", "True"), ("Ready", "False")]);
    let middle = startup_has_ready_condition(&[("Ready", "False"), ("Ready", "True"), ("PodScheduled", "True")]);
    let last = startup_has_ready_condition(&[("PodScheduled", "True"), ("Ready", "True")]);
    let none = startup_has_ready_condition(&[("Ready", "False"), ("PodScheduled", "True")]);
    let empty = startup_has_ready_condition(&[]);
    assert(first && middle && last && !none && !empty); // checks startup_has_ready_condition_rule with native_startup_termination::startup_ready_can_appear_anywhere_in_the_provider_list in native_startup_termination::startup_history_reads_the_complete_ready_condition_list
}


}
