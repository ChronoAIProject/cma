use cma_core_store::agent_failure_pacing::rules::*;
use vstd::prelude::*;

verus! {

proof fn classes_differ()
    ensures
        "agent_runtime_unavailable"@ != "agent_parent_not_ready"@,
        "agent_runtime_unavailable"@ != "agent_open_failed"@,
        "agent_parent_not_ready"@ != "agent_open_failed"@,
{
    reveal_strlit("agent_runtime_unavailable"); reveal_strlit("agent_parent_not_ready"); reveal_strlit("agent_open_failed");
    assert("agent_runtime_unavailable"@.len() == 25 && "agent_parent_not_ready"@.len() == 22 && "agent_open_failed"@.len() == 17);
}

fn the_counter_starts_at_zero() {
    let absent = command_counter(CommandCounter::Absent);
    let stored = command_counter(CommandCounter::Signed(7));
    let negative = command_counter(CommandCounter::Signed(-1));
    let other = command_counter(CommandCounter::Other);
    assert(absent == Some(0u64) && stored == Some(7u64) && negative is None && other is None); // checks pacing_command_counter_rule with failure_pacing_client::the_counter_starts_at_zero in failure_pacing::the_stored_counter_keeps_its_exact_type
}

fn only_two_failures_are_paced() {
    let outage = paced_class("agent_runtime_unavailable");
    let parent = paced_class("agent_parent_not_ready");
    let other = paced_class("agent_open_failed");
    proof { classes_differ(); }
    assert(outage && parent && !other); // checks pacing_class_rule with failure_pacing_client::only_two_failures_are_paced in failure_pacing::only_the_two_named_failures_have_a_first_delay
}

fn one_failure_is_evidence() {
    let log = failure_evidence(1, false);
    let marker = failure_evidence(0, true);
    let none = failure_evidence(0, false);
    let both = failure_evidence(1, true);
    let many = failure_evidence(2, false);
    assert(log == Some(FailureEvidence::PublishedLog) && marker == Some(FailureEvidence::RepeatedMarker) && none is None && both is None && many is None); // checks pacing_evidence_rule with failure_pacing_client::one_failure_is_evidence in failure_pacing::exactly_one_observation_is_evidence
}

fn other_steps_are_not_connection_failures() {
    let exact = connection_failure_step(Some("work_step_failed"), Some("publish_connection"));
    let step = connection_failure_step(Some("work_step_failed"), Some("close_process"));
    let kind = connection_failure_step(Some("work_step_completed"), Some("publish_connection"));
    let absent = connection_failure_step(None, None);
    proof {
        reveal_strlit("publish_connection"); reveal_strlit("close_process");
        reveal_strlit("work_step_failed"); reveal_strlit("work_step_completed");
        assert("publish_connection"@.len() != "close_process"@.len());
        assert("work_step_failed"@.len() != "work_step_completed"@.len());
    }
    assert(exact && !step && !kind && !absent); // checks pacing_failure_step_rule with failure_pacing_client::other_steps_are_not_connection_failures in failure_pacing::only_the_historical_connection_step_is_a_failure
}

fn the_first_delay_is_the_agents_own() {
    let retry = FailedRetry { class: "agent_runtime_unavailable", reattachable: true, leased: false, appended_at: Some(100), ready_at: Some(105) };
    let exact = pacing_base(&retry);
    let longest = pacing_base(&FailedRetry { ready_at: Some(399), ..retry });
    let long = pacing_base(&FailedRetry { ready_at: Some(400), ..retry });
    let now = pacing_base(&FailedRetry { ready_at: Some(100), ..retry });
    let leased = pacing_base(&FailedRetry { leased: true, ..retry });
    let stopped = pacing_base(&FailedRetry { reattachable: false, ..retry });
    let unread = pacing_base(&FailedRetry { appended_at: None, ..retry });
    let other = pacing_base(&FailedRetry { class: "agent_open_failed", ..retry });
    proof { classes_differ(); }
    assert(exact == Some(5u64) && longest == Some(299u64) && long is None && now is None && leased is None && stopped is None && unread is None && other is None); // checks pacing_base_rule with failure_pacing_client::the_first_delay_is_the_agents_own in failure_pacing::only_the_two_named_failures_have_a_first_delay
}

fn only_the_directly_preceding_failure_continues() {
    let parents = ObservedParents { command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let kept = StoredPacing {
        class: "agent_runtime_unavailable", agent_revision: 10, parents, attempts: 6, repeats: 3, ready_at: "12:00", until: None };
    let next = pacing_repeats(Some(kept), "agent_runtime_unavailable", &parents, 12, 7);
    let capped = pacing_repeats(Some(StoredPacing { repeats: 4, ..kept }), "agent_runtime_unavailable", &parents, 12, 7);
    let first = pacing_repeats(None, "agent_runtime_unavailable", &parents, 12, 7);
    let class = pacing_repeats(Some(kept), "agent_parent_not_ready", &parents, 12, 7);
    let moved = pacing_repeats(Some(kept), "agent_runtime_unavailable", &ObservedParents { worktree: 6, ..parents }, 12, 7);
    let command = pacing_repeats(Some(kept), "agent_runtime_unavailable", &ObservedParents { command_generation: 1, ..parents }, 12, 7);
    let revision = pacing_repeats(Some(kept), "agent_runtime_unavailable", &parents, 13, 7);
    let attempt = pacing_repeats(Some(kept), "agent_runtime_unavailable", &parents, 12, 8);
    let invalid = pacing_repeats(Some(StoredPacing { repeats: 5, ..kept }), "agent_runtime_unavailable", &parents, 12, 7);
    proof { classes_differ(); }
    assert(next == 4 && capped == 4 && first == 0 && class == 0 && moved == 0 && command == 0 && revision == 0 && attempt == 0 && invalid == 0); // checks pacing_repeats_rule with failure_pacing_client::only_the_directly_preceding_failure_continues in failure_pacing::only_the_preceding_failure_continues_the_delay
}

fn each_repeat_doubles_up_to_five_minutes() {
    let first = pacing_delay(5, 0);
    let second = pacing_delay(5, 1);
    let fifth = pacing_delay(5, 4);
    let capped = pacing_delay(40, 3);
    let long = pacing_delay(299, 1);
    assert(first == 5 && second == 10 && fifth == 80 && capped == 300 && long == 300); // checks pacing_delay_rule with failure_pacing_client::each_repeat_doubles_up_to_five_minutes in failure_pacing::each_repeat_doubles_the_delay_up_to_five_minutes
}

fn only_the_recorded_attempt_is_delayed() {
    let parents = ObservedParents { command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let pacing = StoredPacing {
        class: "agent_parent_not_ready", agent_revision: 10, parents, attempts: 6, repeats: 4, ready_at: "12:00", until: Some(400) };
    let work = PacedWork { reattachable: true, ready_at: "12:00", attempts: 6 };
    let exact = pacing_applies(&pacing, &work, Some(100));
    let far = pacing_applies(&pacing, &work, Some(99));
    let over = pacing_applies(&pacing, &work, Some(400));
    let unread = pacing_applies(&pacing, &work, None);
    let attempt = pacing_applies(&pacing, &PacedWork { attempts: 7, ..work }, Some(100));
    let ready = pacing_applies(&pacing, &PacedWork { ready_at: "12:001", ..work }, Some(100));
    let stopped = pacing_applies(&pacing, &PacedWork { reattachable: false, ..work }, Some(100));
    let invalid = pacing_applies(&StoredPacing { repeats: 5, ..pacing }, &work, Some(100));
    let other = pacing_applies(&StoredPacing { class: "agent_open_failed", ..pacing }, &work, Some(100));
    proof {
        classes_differ();
        reveal_strlit("12:00"); reveal_strlit("12:001");
        assert("12:00"@.len() != "12:001"@.len());
    }
    assert(exact && !far && !over && !unread && !attempt && !ready && !stopped && !invalid && !other); // checks pacing_applies_rule with failure_pacing_client::only_the_recorded_attempt_is_delayed in failure_pacing::a_hint_delays_only_its_own_attempt
}

fn a_new_revision_or_command_wakes_the_agent() {
    let parents = ObservedParents { command_generation: 2, sandbox: 3, workspace: 4, worktree: 5 };
    let pacing = StoredPacing {
        class: "agent_parent_not_ready", agent_revision: 10, parents, attempts: 6, repeats: 4, ready_at: "12:00", until: Some(400) };
    let exact = agent_unchanged(&pacing, 10, Some(2));
    let revision = agent_unchanged(&pacing, 11, Some(2));
    let command = agent_unchanged(&pacing, 10, Some(3));
    let unread = agent_unchanged(&pacing, 10, None);
    assert(exact && !revision && !command && !unread); // checks pacing_agent_unchanged_rule with failure_pacing_client::a_new_revision_or_command_wakes_the_agent in failure_pacing::one_changed_revision_wakes_the_work
}

fn both_stored_revisions_keep_a_parent() {
    let exact = parent_unchanged(8, Some(8), Some(8));
    let envelope = parent_unchanged(8, Some(9), Some(8));
    let record = parent_unchanged(8, Some(8), Some(9));
    let absent = parent_unchanged(8, Some(8), None);
    assert(exact && !envelope && !record && !absent); // checks pacing_parent_unchanged_rule with failure_pacing_client::both_stored_revisions_keep_a_parent in failure_pacing::one_changed_revision_wakes_the_work
}

fn the_latest_delay_ends_in_five_minutes() {
    let usual = latest_delay("12:00", Some(100));
    let last = latest_delay("12:00", Some(u64::MAX));
    let unread = latest_delay("12:00", None);
    assert((usual matches LatestDelay::Second(end) && end == 400) && (last matches LatestDelay::Second(end) && end == u64::MAX) && (unread matches LatestDelay::Unread(now) && now@ == "12:00"@)); // checks pacing_latest_rule with failure_pacing_client::the_latest_delay_ends_in_five_minutes in failure_pacing::the_latest_delay_ends_in_five_minutes
}

fn a_hint_sets_the_ready_time() {
    let ordinary = paced_ready(Decision::Ordinary, 5u8, 9u8);
    let woken = paced_ready(Decision::Wake, 5u8, 9u8);
    let held = paced_ready(Decision::Hold, 5u8, 9u8);
    assert(ordinary == Some(5u8) && woken == Some(9u8) && held is None); // checks paced_ready_rule with failure_pacing_client::a_hint_sets_the_ready_time in failure_pacing::a_hint_sets_the_ready_time
}

}
