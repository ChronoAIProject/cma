use cma_sandbox_adapter::assignment_policy::*;
use vstd::prelude::*;

verus! {

pub fn assignment_requires_all_three_identity_fields() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let expected = ("a", "a", "a");
    let correct = assignment_authority(expected, expected);
    let name = assignment_authority(("b", "a", "a"), expected);
    let uid = assignment_authority(("a", "b", "a"), expected);
    let pod = assignment_authority(("a", "a", "b"), expected);
    assert(correct && !name && !uid && !pod); // checks assignment_authority_rule with assignment_transport::assignment_requires_all_three_identity_fields in assignment_transport::assignment_checks_authority_fields_without_defaulting
}

pub fn assignment_keeps_exact_optional_labels() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let correct = assignment_label_matches(Some("a"), Some("a"));
    let missing = assignment_label_matches(None, Some("a"));
    let absent = assignment_label_matches(None, None);
    let wrong = assignment_label_matches(Some("a"), Some("b"));
    assert(correct && !missing && absent && !wrong); // checks assignment_label_rule with assignment_transport::assignment_keeps_exact_optional_labels in assignment_transport::assignment_checks_authority_fields_without_defaulting
}

pub fn assignment_requires_all_observed_annotations() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let expected = (Some("a"), Some("b"), Some("a"));
    let correct = assignment_annotations_match(expected, expected);
    let wrong_id = assignment_annotations_match((Some("b"), Some("b"), Some("a")), expected);
    let wrong_generation = assignment_annotations_match((Some("a"), Some("a"), Some("a")), expected);
    let missing_home = assignment_annotations_match((Some("a"), Some("b"), None), expected);
    assert(correct && !wrong_id && !wrong_generation && !missing_home); // checks assignment_annotations_rule with assignment_transport::assignment_requires_all_observed_annotations in assignment_transport::assignment_checks_authority_fields_without_defaulting
}

pub fn only_native_success_acknowledges_assignment() {
    proof { reveal_strlit("Success"); reveal_strlit("Failure"); }
    let correct = assignment_success(Some("Success"));
    let refused = assignment_success(Some("Failure"));
    let missing = assignment_success(None);
    assert(correct && !refused && !missing); // checks assignment_success_rule with assignment_transport::only_native_success_acknowledges_assignment in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn only_exit_code_causes_supply_an_assignment_code() {
    proof { reveal_strlit("ExitCode"); reveal_strlit("Other"); }
    let correct = is_exit_code_cause(Some("ExitCode"));
    let refused = is_exit_code_cause(Some("Other"));
    let missing = is_exit_code_cause(None);
    assert(correct && !refused && !missing); // checks assignment_exit_cause_rule with assignment_transport::only_exit_code_causes_supply_an_assignment_code in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn assignment_refuses_permanently_only_for_exact_status_and_exit_range() {
    proof { reveal_strlit("Failure"); reveal_strlit("Success"); reveal_strlit("NonZeroExitCode"); reveal_strlit("Other"); }
    let low = assignment_refusal_exit(Some("Failure"), Some("NonZeroExitCode"), Some(1));
    let high = assignment_refusal_exit(Some("Failure"), Some("NonZeroExitCode"), Some(127));
    let high_refused = assignment_refusal_exit(Some("Failure"), Some("NonZeroExitCode"), Some(128));
    let low_refused = assignment_refusal_exit(Some("Failure"), Some("NonZeroExitCode"), Some(0));
    let status_refused = assignment_refusal_exit(Some("Success"), Some("NonZeroExitCode"), Some(127));
    let reason_refused = assignment_refusal_exit(Some("Failure"), Some("Other"), Some(127));
    assert(low == Some(1) && high == Some(127) && high_refused == None && low_refused == None && status_refused == None && reason_refused == None); // checks assignment_exit_rule with assignment_transport::assignment_refuses_permanently_only_for_exact_status_and_exit_range in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn contradictory_refusal_is_denied_before_other_tags() {
    proof { reveal_strlit("invalid"); reveal_strlit("refused"); reveal_strlit("other"); reveal_strlit("error"); reveal_strlit(""); }
    let denied = assignment_refusal_kind(Some("error"), Some(false), Some("invalid"), Some("refused"));
    let invalid = assignment_refusal_kind(Some("error"), Some(true), Some("invalid"), Some("refused"));
    let explicit = assignment_refusal_kind(Some("error"), Some(true), Some("other"), Some("refused"));
    let class = assignment_refusal_kind(Some("error"), None, None, Some("refused"));
    let missing = assignment_refusal_kind(None, Some(true), Some("invalid"), Some("refused"));
    let blank = assignment_refusal_kind(Some(""), Some(true), Some("invalid"), Some("refused"));
    assert(denied == None && invalid == Some(TypedAssignmentRefusal::InvalidContract) && explicit == Some(TypedAssignmentRefusal::ExplicitRefusal) && class == Some(TypedAssignmentRefusal::RefusedClass) && missing.is_none() && blank.is_none()); // checks assignment_refusal_kind_rule with assignment_transport::contradictory_refusal_is_denied_before_other_tags in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn assignment_reuses_only_the_original_speculative_name() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); }
    let exact = assignment_candidate_name_matches("pod", "pod");
    let changed = assignment_candidate_name_matches("pod", "other");
    assert(exact && !changed); // checks assignment_candidate_name_rule with assignment_transport::assignment_reuses_only_the_original_speculative_name in assignment_transport::assignment_receipt_keeps_both_observations_and_the_speculative_name
}

pub fn assignment_requires_unchanged_annotations_and_spec() {
    let exact = assignment_receipt_keeps_authority(true, true);
    let changed_annotation = assignment_receipt_keeps_authority(false, true);
    let changed_spec = assignment_receipt_keeps_authority(true, false);
    assert(exact && !changed_annotation && !changed_spec); // checks assignment_receipt_authority_rule with assignment_transport::assignment_requires_unchanged_annotations_and_spec in assignment_transport::assignment_receipt_keeps_both_observations_and_the_speculative_name
}

pub fn only_nonempty_bounded_stderr_can_be_classified() {
    let empty = refusal_input_allowed(0);
    let exact = refusal_input_allowed(4096);
    let over = refusal_input_allowed(4097);
    assert(!empty && exact && !over); // checks assignment_refusal_input_rule with assignment_transport::only_nonempty_bounded_stderr_can_be_classified in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn assignment_output_accepts_the_last_permitted_byte() {
    let exact = assignment_output_fits(1024, 1024);
    let over = assignment_output_fits(1025, 1024);
    assert(exact && !over); // checks assignment_output_rule with assignment_transport::assignment_output_accepts_the_last_permitted_byte in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn stderr_precedes_stdout_in_assignment_diagnostics() {
    let stdout: &[u8] = &[1u8];
    let stderr: &[u8] = &[2u8];
    let empty: &[u8] = &[];
    proof { assert(stdout@ =~= seq![1u8]); assert(stderr@ =~= seq![2u8]); assert(empty@ =~= seq![]); }
    let both = assignment_detail(stdout, stderr);
    let out_only = assignment_detail(stdout, empty);
    assert(both@ =~= seq![2u8] && out_only@ =~= seq![1u8]); // checks assignment_detail_rule with assignment_transport::stderr_precedes_stdout_in_assignment_diagnostics in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

pub fn all_nonexempt_values_at_the_byte_threshold_are_private() {
    proof {
        reveal_strlit("SECRET");
        reveal_strlit("CHRONO_SANDBOX_ID");
        reveal_strlit("CHRONO_RUNTIME_GENERATION");
        reveal_strlit("CHRONO_RUNTIME_HOME_IDENTITY");
    }
    let low = assignment_secret("SECRET", 5);
    let exact = assignment_secret("SECRET", 6);
    let id = assignment_secret("CHRONO_SANDBOX_ID", 64);
    let generation = assignment_secret("CHRONO_RUNTIME_GENERATION", 64);
    let home = assignment_secret("CHRONO_RUNTIME_HOME_IDENTITY", 64);
    assert(!low && exact && !id && !generation && !home); // checks assignment_secret_rule with assignment_transport::all_nonexempt_values_at_the_byte_threshold_are_private in assignment_transport::assignment_keeps_typed_refusal_and_size_edges
}

}
