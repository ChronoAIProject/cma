use cma_sandbox_adapter::runtime_stream_receiver_policy::*;
use vstd::prelude::*;

verus! {

pub fn receiver_generation_limits_follow_the_requested_transition() {
    let replacement = receiver_transition_generation(ReceiverTransition::Replacement, Some(1), 2);
    let same_replacement = receiver_transition_generation(ReceiverTransition::Replacement, Some(2), 2);
    let same_pause = receiver_transition_generation(ReceiverTransition::Pause, Some(2), 2);
    let old_pause = receiver_transition_generation(ReceiverTransition::Pause, Some(1), 2);
    let retired = receiver_transition_generation(ReceiverTransition::Retirement, Some(2), 2);
    let old_retired = receiver_transition_generation(ReceiverTransition::Retirement, Some(1), 2);
    let zero = receiver_transition_generation(ReceiverTransition::Pause, Some(0), 2);
    let missing = receiver_transition_generation(ReceiverTransition::Retirement, None, 2);
    assert(replacement && !same_replacement && same_pause && old_pause && retired && !old_retired && !zero && !missing); // checks receiver_transition_generation_rule with runtime_stream_receiver::receiver_generation_limits_follow_the_requested_transition in runtime_stream_receiver::receiver_subject_rule_distinguishes_transition_generations
}

pub fn receiver_requires_the_actual_name_uid_and_nonempty_pod_uid() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); reveal_strlit("uid"); }
    let matches = receiver_captured_identity("a", "uid", "a", "uid", "uid");
    let wrong_name = receiver_captured_identity("a", "uid", "b", "uid", "uid");
    let wrong_uid = receiver_captured_identity("a", "uid", "a", "b", "uid");
    let missing_pod_uid = receiver_captured_identity("a", "uid", "a", "uid", "");
    assert(matches && !wrong_name && !wrong_uid && !missing_pod_uid); // checks receiver_captured_identity_rule with runtime_stream_receiver::receiver_requires_the_actual_name_uid_and_nonempty_pod_uid in runtime_stream_receiver::receiver_subject_rule_distinguishes_transition_generations
}

pub fn receiver_member_state_has_distinct_checks_for_each_transition() {
    proof { reveal_strlit("Running"); reveal_strlit("Suspended"); reveal_strlit("a"); reveal_strlit("2"); reveal_strlit("3"); }
    let replaced = receiver_member_observation(ReceiverTransition::Replacement, "a", "a", false, true, Some("Running"), Some("a"), "a", Some("2"), "2");
    let still_starting = receiver_member_observation(ReceiverTransition::Replacement, "a", "a", false, false, Some("Running"), Some("a"), "a", Some("2"), "2");
    let paused = receiver_member_observation(ReceiverTransition::Pause, "a", "a", false, false, Some("Suspended"), Some("a"), "a", Some("2"), "2");
    let wrong_generation = receiver_member_observation(ReceiverTransition::Pause, "a", "a", false, false, Some("Suspended"), Some("a"), "a", Some("3"), "2");
    let retired = receiver_member_observation(ReceiverTransition::Retirement, "a", "a", true, false, None, Some("a"), "a", None, "2");
    let live = receiver_member_observation(ReceiverTransition::Retirement, "a", "a", false, false, None, Some("a"), "a", None, "2");
    assert(replaced && !still_starting && paused && !wrong_generation && retired && !live); // checks receiver_member_observation_rule with runtime_stream_receiver::receiver_member_state_has_distinct_checks_for_each_transition in runtime_stream_receiver::pause_receiver_requires_the_suspended_member_and_both_absences
}

pub fn differently_named_predecessor_needs_a_second_witness() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let same = receiver_needs_second_absence("a", "a");
    let different = receiver_needs_second_absence("a", "b");
    assert(!same && different); // checks receiver_needs_second_absence_rule with runtime_stream_receiver::differently_named_predecessor_needs_a_second_witness in runtime_stream_receiver::pause_receiver_requires_the_suspended_member_and_both_absences
}

pub fn retired_receiver_matches_all_captured_fields() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); }
    let exact = retired_receiver_identity("a", "a", "a", "a", "a", 2, Some(2));
    let wrong_name = retired_receiver_identity("a", "a", "b", "a", "a", 2, Some(2));
    let wrong_uid = retired_receiver_identity("a", "a", "a", "b", "a", 2, Some(2));
    let blank_pod = retired_receiver_identity("a", "a", "a", "a", "", 2, Some(2));
    let old = retired_receiver_identity("a", "a", "a", "a", "a", 2, Some(1));
    let zero = retired_receiver_identity("a", "a", "a", "a", "a", 0, Some(0));
    let missing = retired_receiver_identity("a", "a", "a", "a", "a", 2, None);
    assert(exact && !wrong_name && !wrong_uid && !blank_pod && !old && !zero && !missing); // checks retired_receiver_identity_rule with runtime_stream_receiver::retired_receiver_matches_all_captured_fields in runtime_stream_receiver::retired_receiver_policy_keeps_each_original_witness
}

pub fn retired_member_requires_original_name_and_deletion() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let original = retired_member_state("a", "a", true, Some("a"), "a");
    let renamed = retired_member_state("b", "a", true, Some("a"), "a");
    let live = retired_member_state("a", "a", false, Some("a"), "a");
    let foreign = retired_member_state("a", "a", true, Some("b"), "a");
    let missing = retired_member_state("a", "a", true, None, "a");
    assert(original && !renamed && !live && !foreign && !missing); // checks retired_member_state_rule with runtime_stream_receiver::retired_member_requires_original_name_and_deletion in runtime_stream_receiver::retired_receiver_policy_keeps_each_original_witness
}

pub fn retired_pods_require_each_named_absence() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let same = retired_pod_absence("a", "a", Some("a"), None);
    let both = retired_pod_absence("a", "b", Some("a"), Some("b"));
    let missing_first = retired_pod_absence("a", "b", None, Some("b"));
    let missing_second = retired_pod_absence("a", "b", Some("a"), None);
    assert(same && both && !missing_first && !missing_second); // checks retired_pod_absence_rule with runtime_stream_receiver::retired_pods_require_each_named_absence in runtime_stream_receiver::retired_receiver_policy_keeps_each_original_witness
}

pub fn retired_second_read_follows_a_successful_first_read() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let different = retired_second_read_needed("a", "b", Some("a"));
    let same = retired_second_read_needed("a", "a", Some("a"));
    let pending = retired_second_read_needed("a", "b", None);
    assert(different && !same && !pending); // checks retired_second_read_rule with runtime_stream_receiver::retired_second_read_follows_a_successful_first_read in runtime_stream_receiver::retired_receiver_policy_keeps_each_original_witness
}

}
