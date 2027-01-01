use cma_sandbox_adapter::nonexecuting_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_all_provider_observations() {
    let late_match = contains_observation(&[false, false, true], true);
    let mid_refusal = contains_observation(&[true, false, true], false);
    let first_refusal = contains_observation(&[false, true, true], false);
    let late_refusal = contains_observation(&[true, true, false], false);
    let clean = contains_observation(&[true, true, true], false);
    let empty = contains_observation(&[], true);
    assert(late_match && mid_refusal && first_refusal && late_refusal && !clean && !empty); // checks nonexecuting_contains_observation_rule with nonexecuting_policy::check_all_provider_observations in nonexecuting_policy::native_matching_observations_use_the_complete_list
}

pub fn check_identifier_allowed() {
    let case_0 = identifier_allowed(512, false);
    let case_1 = identifier_allowed(513, false);
    let case_2 = identifier_allowed(0, false);
    let case_3 = identifier_allowed(1, true);
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks nonexecuting_identifier_allowed_rule with nonexecuting_policy::check_identifier_allowed in nonexecuting_policy::native_identifier_allowed
}

pub fn check_inspectable_phase() {
    proof { reveal_strlit("Running"); reveal_strlit("Failed"); reveal_strlit("Pending"); }
    let case_0 = inspectable_phase(false, Some("Running"));
    let case_1 = inspectable_phase(false, Some("Failed"));
    let case_2 = inspectable_phase(true, Some("Running"));
    let case_3 = inspectable_phase(false, Some("Pending"));
    assert(case_0 && case_1 && !case_2 && !case_3); // checks nonexecuting_inspectable_phase_rule with nonexecuting_policy::check_inspectable_phase in nonexecuting_policy::native_inspectable_phase
}

pub fn check_inspection_mode() {
    proof { reveal_strlit("Suspended"); reveal_strlit("Running"); }
    let case_0 = inspection_mode(Some("Suspended"));
    let case_1 = inspection_mode(Some("Running"));
    let case_2 = inspection_mode(None);
    assert(!case_0 && case_1 && case_2); // checks nonexecuting_inspection_mode_rule with nonexecuting_policy::check_inspection_mode in nonexecuting_policy::native_inspection_mode
}

pub fn check_single_runtime() {
    proof { reveal_strlit("runtime"); reveal_strlit("other"); }
    let case_0 = single_runtime(1, Some("runtime"));
    let case_1 = single_runtime(2, Some("runtime"));
    let case_2 = single_runtime(1, Some("other"));
    let case_3 = single_runtime(0, None);
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks nonexecuting_single_runtime_rule with nonexecuting_policy::check_single_runtime in nonexecuting_policy::native_single_runtime
}

pub fn check_observed_image_matches() {
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let case_0 = observed_image_matches(Some("one"), "one");
    let case_1 = observed_image_matches(Some("one"), "two");
    let case_2 = observed_image_matches(None, "one");
    assert(case_0 && !case_1 && !case_2); // checks nonexecuting_observed_image_matches_rule with nonexecuting_policy::check_observed_image_matches in nonexecuting_policy::native_observed_image_matches
}

pub fn check_home_mount_matches() {
    proof { reveal_strlit("home"); reveal_strlit("other"); reveal_strlit("a"); reveal_strlit("b"); }
    let case_0 = home_mount_matches("home", Some(("a", None)), "a");
    let case_1 = home_mount_matches("home", Some(("a", Some(false))), "a");
    let case_2 = home_mount_matches("home", Some(("a", Some(true))), "a");
    let case_3 = home_mount_matches("other", Some(("a", None)), "a");
    let case_4 = home_mount_matches("home", Some(("a", None)), "b");
    let case_5 = home_mount_matches("home", None, "a");
    assert(case_0 && case_1 && !case_2 && !case_3 && !case_4 && !case_5); // checks nonexecuting_home_mount_matches_rule with nonexecuting_policy::check_home_mount_matches in nonexecuting_policy::native_home_mount_matches
}

pub fn check_stopped_container_allowed() {
    let case_0 = stopped_container_allowed(false, None, 0);
    let case_1 = stopped_container_allowed(false, None, -1);
    let case_2 = stopped_container_allowed(false, Some(true), 0);
    let case_3 = stopped_container_allowed(true, Some(false), 0);
    assert(case_0 && !case_1 && !case_2 && !case_3); // checks nonexecuting_stopped_container_allowed_rule with nonexecuting_policy::check_stopped_container_allowed in nonexecuting_policy::native_stopped_container_allowed
}

pub fn check_stopped_exit_source() {
    proof { reveal_strlit("CrashLoopBackOff"); reveal_strlit("Pending"); }
    let case_0 = stopped_exit_source(false, Some(Some("CrashLoopBackOff")), false, 1);
    let case_1 = stopped_exit_source(false, Some(Some("CrashLoopBackOff")), false, 0);
    let case_2 = stopped_exit_source(false, None, true, 0);
    let case_3 = stopped_exit_source(true, None, true, 0);
    let case_4 = stopped_exit_source(false, Some(Some("CrashLoopBackOff")), true, 1);
    let case_5 = stopped_exit_source(false, Some(None), false, 1);
    let case_6 = stopped_exit_source(false, Some(Some("Pending")), false, 1);
    assert(case_0 == ExitSource::Previous && case_1 == ExitSource::None && case_2 == ExitSource::Current && case_3 == ExitSource::None && case_4 == ExitSource::None && case_5 == ExitSource::None && case_6 == ExitSource::None); // checks nonexecuting_stopped_exit_source_rule with nonexecuting_policy::check_stopped_exit_source in nonexecuting_policy::native_stopped_exit_source
}

pub fn check_stopped_exit_allowed() {
    proof { reveal_strlit("Error"); reveal_strlit("Other"); }
    let case_0 = stopped_exit_allowed(Some("Error"), 1, None, true, true, false);
    let case_1 = stopped_exit_allowed(Some("Error"), 1, Some(0), true, true, false);
    let case_2 = stopped_exit_allowed(Some("Error"), 1, None, true, true, true);
    let case_3 = stopped_exit_allowed(Some("Error"), 1, Some(1), true, true, false);
    let case_4 = stopped_exit_allowed(Some("Error"), 0, None, true, true, false);
    let case_5 = stopped_exit_allowed(Some("Error"), 1, None, false, true, false);
    let case_6 = stopped_exit_allowed(Some("Other"), 1, None, true, true, false);
    assert(case_0 && case_1 && !case_2 && !case_3 && !case_4 && !case_5 && !case_6); // checks nonexecuting_stopped_exit_allowed_rule with nonexecuting_policy::check_stopped_exit_allowed in nonexecuting_policy::native_stopped_exit_allowed
}

pub fn check_reported_container_matches() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let case_0 = reported_container_matches(None, "a");
    let case_1 = reported_container_matches(Some("a"), "a");
    let case_2 = reported_container_matches(Some("b"), "a");
    assert(case_0 && case_1 && !case_2); // checks nonexecuting_reported_container_matches_rule with nonexecuting_policy::check_reported_container_matches in nonexecuting_policy::native_reported_container_matches
}

pub fn check_ephemeral_status_allowed() {
    let case_0 = ephemeral_status_allowed(false, false, None, 0, false);
    let case_1 = ephemeral_status_allowed(false, false, None, 0, true);
    let case_2 = ephemeral_status_allowed(true, false, None, 0, false);
    let case_3 = ephemeral_status_allowed(false, true, None, 0, false);
    let case_4 = ephemeral_status_allowed(false, false, Some(true), 0, false);
    let case_5 = ephemeral_status_allowed(false, false, None, 1, false);
    assert(case_0 && !case_1 && !case_2 && !case_3 && !case_4 && !case_5); // checks nonexecuting_ephemeral_status_allowed_rule with nonexecuting_policy::check_ephemeral_status_allowed in nonexecuting_policy::native_ephemeral_status_allowed
}

pub fn check_ephemeral_exit_allowed() {
    let case_0 = ephemeral_exit_allowed(false, false, true, true, true);
    let case_1 = ephemeral_exit_allowed(false, false, true, true, false);
    let case_2 = ephemeral_exit_allowed(false, false, true, false, true);
    let case_3 = ephemeral_exit_allowed(true, false, true, true, true);
    let case_4 = ephemeral_exit_allowed(false, true, true, true, true);
    let case_5 = ephemeral_exit_allowed(false, false, false, true, true);
    assert(case_0 && !case_1 && !case_2 && !case_3 && !case_4 && !case_5); // checks nonexecuting_ephemeral_exit_allowed_rule with nonexecuting_policy::check_ephemeral_exit_allowed in nonexecuting_policy::native_ephemeral_exit_allowed
}

pub fn check_same_optional_identifier() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let case_0 = same_optional_identifier(Some("a"), Some("a"));
    let case_1 = same_optional_identifier(Some("a"), Some("b"));
    let case_2 = same_optional_identifier(None, Some("a"));
    let case_3 = same_optional_identifier(None, None);
    assert(case_0 && !case_1 && !case_2 && case_3); // checks nonexecuting_same_optional_identifier_rule with nonexecuting_policy::check_same_optional_identifier in nonexecuting_policy::native_same_optional_identifier
}

pub fn check_completed_init_allowed() {
    let case_0 = completed_init_allowed(false, false, Some((0, true)));
    let case_1 = completed_init_allowed(false, false, Some((0, false)));
    let case_2 = completed_init_allowed(false, false, Some((1, true)));
    let case_3 = completed_init_allowed(false, true, Some((0, true)));
    let case_4 = completed_init_allowed(true, false, Some((0, true)));
    assert(case_0 && !case_1 && !case_2 && !case_3 && !case_4); // checks nonexecuting_completed_init_allowed_rule with nonexecuting_policy::check_completed_init_allowed in nonexecuting_policy::native_completed_init_allowed
}

pub fn check_proof_version() {
    let case_0 = proof_version(true);
    let case_1 = proof_version(false);
    assert(case_0 == 2 && case_1 == 1); // checks nonexecuting_proof_version_rule with nonexecuting_policy::check_proof_version in nonexecuting_policy::native_proof_version
}

pub fn check_proof_length_allowed() {
    let case_0 = proof_length_allowed(4096);
    let case_1 = proof_length_allowed(4097);
    assert(case_0 && !case_1); // checks nonexecuting_proof_length_allowed_rule with nonexecuting_policy::check_proof_length_allowed in nonexecuting_policy::native_proof_length_allowed
}

pub fn check_valid_sandbox_generation() {
    let case_0 = valid_sandbox_generation(1);
    let case_1 = valid_sandbox_generation(0);
    let case_2 = valid_sandbox_generation(-1);
    assert(case_0 && !case_1 && !case_2); // checks nonexecuting_valid_sandbox_generation_rule with nonexecuting_policy::check_valid_sandbox_generation in nonexecuting_policy::native_valid_sandbox_generation
}

pub fn check_idle_reread_matches() {
    proof { reveal_strlit("41"); reveal_strlit("42"); }
    let unchanged = idle_reread_matches(true, Some("41"), Some("41"));
    let different_pod = idle_reread_matches(false, Some("41"), Some("41"));
    let different_version = idle_reread_matches(true, Some("42"), Some("41"));
    let missing_version = idle_reread_matches(true, None, Some("41"));
    let both_absent = idle_reread_matches(true, None, None);
    assert(unchanged && !different_pod && !different_version && !missing_version && both_absent); // checks nonexecuting_idle_reread_matches_rule with nonexecuting_policy::check_idle_reread_matches in nonexecuting_policy::native_idle_reread_matches
}

pub fn check_suspension_evidence_matches() {
    let equivalent = suspension_evidence_matches(Some(true));
    let changed = suspension_evidence_matches(Some(false));
    let missing = suspension_evidence_matches(None);
    assert(equivalent && !changed && !missing); // checks nonexecuting_suspension_evidence_matches_rule with nonexecuting_policy::check_suspension_evidence_matches in nonexecuting_policy::native_suspension_evidence_matches
}

pub fn check_prior_exit_available() {
    let prior_exit = prior_exit_available(false, false, true);
    let running = prior_exit_available(true, false, true);
    let waiting = prior_exit_available(false, true, true);
    let missing = prior_exit_available(false, false, false);
    assert(prior_exit && !running && !waiting && !missing); // checks nonexecuting_prior_exit_available_rule with nonexecuting_policy::check_prior_exit_available in nonexecuting_policy::native_prior_exit_available
}

pub fn check_timestamps_ordered() {
    let equal = timestamps_ordered(Some(-1), Some(-1));
    let later = timestamps_ordered(Some(1000000000), Some(1000000001));
    let earlier = timestamps_ordered(Some(1000000001), Some(1000000000));
    let missing_start = timestamps_ordered(None, Some(1));
    let missing_end = timestamps_ordered(Some(1), None);
    assert(equal && later && !earlier && !missing_start && !missing_end); // checks nonexecuting_timestamps_ordered_rule with nonexecuting_policy::check_timestamps_ordered in nonexecuting_policy::native_timestamps_ordered
}

pub fn check_same_roster_length() {
    let empty = same_roster_length(0, 0);
    let equal = same_roster_length(2, 2);
    let extra = same_roster_length(2, 1);
    let missing = same_roster_length(1, 2);
    assert(empty && equal && !extra && !missing); // checks nonexecuting_same_roster_length_rule with nonexecuting_policy::check_same_roster_length in nonexecuting_policy::native_same_roster_length
}

pub fn check_unique_status_index() {
    proof { reveal_strlit(""); reveal_strlit("one"); reveal_strlit("two"); }
    let names: &[&str] = &["two", "one"];
    let unique = unique_status_index(names, "one", true);
    let duplicate = unique_status_index(&["one", "one"], "one", true);
    let absent = unique_status_index(&["two"], "one", true);
    let empty = unique_status_index(&[""], "", true);
    let initializer_names: &[&str] = &[""];
    let initializer = unique_status_index(initializer_names, "", false);
    proof {
        assert(nonexecuting_unique_status_at(names@, "one", 1));
        assert(nonexecuting_unique_status_at(initializer_names@, "", 0));
    }
    assert(unique == Some(1) && duplicate.is_none() && absent.is_none() && empty.is_none() && initializer == Some(0)); // checks nonexecuting_unique_status_index_rule with nonexecuting_policy::check_unique_status_index in nonexecuting_policy::native_unique_status_index
}

pub fn check_same_text_sequence(left: &[String], right: &[String])
    requires left@.len() == 1, right@.len() == 1, left@[0]@ != right@[0]@,
{
    let unchanged = same_text_sequence(left, left);
    let unequal = same_text_sequence(left, right);
    let extra = same_text_sequence(&[], left);
    assert(unchanged && !unequal && !extra); // checks nonexecuting_same_text_sequence_rule with nonexecuting_policy::check_same_text_sequence in nonexecuting_policy::native_same_text_sequence
}

pub fn check_same_container_fields() {
    let unchanged = same_container_fields(
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        true,
        true,
    );
    let changed_env = same_container_fields(
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        false,
        true,
    );
    let changed_env_from = same_container_fields(
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        ContainerFields { name: "runtime", image: None, command: &[], args: &[] },
        true,
        false,
    );
    assert(unchanged && !changed_env && !changed_env_from); // checks nonexecuting_same_container_fields_rule with nonexecuting_policy::check_same_container_fields in nonexecuting_policy::native_same_container_fields
}

pub fn check_same_mount_fields() {
    proof { reveal_strlit(""); reveal_strlit("sub"); }
    let unchanged = same_mount_fields(
        MountFields { name: "home", path: "/home", read_only: false, sub_path: "", sub_path_expr: "", propagation: None, recursive_read_only: None },
        MountFields { name: "home", path: "/home", read_only: false, sub_path: "", sub_path_expr: "", propagation: None, recursive_read_only: None },
    );
    let changed = same_mount_fields(
        MountFields { name: "home", path: "/home", read_only: false, sub_path: "", sub_path_expr: "", propagation: None, recursive_read_only: None },
        MountFields { name: "home", path: "/home", read_only: false, sub_path: "", sub_path_expr: "sub", propagation: None, recursive_read_only: None },
    );
    assert(unchanged && !changed); // checks nonexecuting_same_mount_fields_rule with nonexecuting_policy::check_same_mount_fields in nonexecuting_policy::native_same_mount_fields
}

}
