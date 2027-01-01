use cma_sandbox_adapter::hosted_control_correlation_policy::*;
use vstd::prelude::*;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn hosted_mutation_admission_has_one_answer<Call4: FnOnce() -> bool>(
    expected_fence: u64, expected_id: &str, actual_fence: u64, actual_id: &str, evidence: Call4, one: bool, other: bool,
)
    requires
        hosted_mutation_receipt_rule(expected_fence, expected_id, actual_fence, actual_id, true)
        ==> evidence.requires(()) && hosted_mutation_evidence_unique(evidence),
        hosted_mutation_admission_rule(expected_fence, expected_id, actual_fence, actual_id, evidence, one),
        hosted_mutation_admission_rule(expected_fence, expected_id, actual_fence, actual_id, evidence, other),
    ensures
        one == other,
{
}

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn hosted_file_entries_admission_has_one_answer<Call2: Fn(&str) -> bool>(
    directory: &str, entries: &[(&str, &str)], path_valid: Call2, one: bool, other: bool,
)
    requires
        hosted_file_entries_validator_defined(entries@, path_valid),
        hosted_file_entries_admission_rule(directory, entries@, path_valid, one),
        hosted_file_entries_admission_rule(directory, entries@, path_valid, other),
    ensures
        one == other,
{
}

}
