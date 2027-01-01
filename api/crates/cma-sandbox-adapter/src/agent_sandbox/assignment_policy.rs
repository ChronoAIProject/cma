//! Exact authority, refusal and diagnostic bounds for native Runtime assignment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("assignment_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STDERR_LIMIT: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypedAssignmentRefusal {
    InvalidContract,
    ExplicitRefusal,
    RefusedClass,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_authority_rule(observed, expected, result)))]
pub fn assignment_authority(observed: (&str, &str, &str), expected: (&str, &str, &str)) -> bool {
    observed.0 == expected.0 && observed.1 == expected.1 && observed.2 == expected.2
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_label_rule(observed, expected, result)))]
pub fn assignment_label_matches(observed: Option<&str>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(observed), Some(expected)) => observed == expected,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_annotations_rule(observed, expected, result)))]
pub fn assignment_annotations_match(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (Option<&str>, Option<&str>, Option<&str>),
) -> bool {
    assignment_label_matches(observed.0, expected.0)
        && assignment_label_matches(observed.1, expected.1)
        && assignment_label_matches(observed.2, expected.2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_success_rule(status, result)))]
pub fn assignment_success(status: Option<&str>) -> bool {
    matches!(status, Some(value) if value == "Success")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_exit_cause_rule(reason, result)))]
pub fn is_exit_code_cause(reason: Option<&str>) -> bool {
    matches!(reason, Some(value) if value == "ExitCode")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_exit_rule(status, reason, code, result)))]
pub fn assignment_refusal_exit(
    status: Option<&str>,
    reason: Option<&str>,
    code: Option<i32>,
) -> Option<i32> {
    if !matches!(status, Some(value) if value == "Failure")
        || !matches!(reason, Some(value) if value == "NonZeroExitCode")
    {
        return None;
    }
    match code {
        Some(value) if value >= 1 && value <= 127 => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_refusal_kind_rule(error, refusal, contract, class, result)))]
pub fn assignment_refusal_kind(
    error: Option<&str>,
    refusal: Option<bool>,
    contract: Option<&str>,
    class: Option<&str>,
) -> Option<TypedAssignmentRefusal> {
    if !matches!(error, Some(error) if !error.is_empty()) || matches!(refusal, Some(false)) {
        None
    } else if matches!(contract, Some(value) if value == "invalid") {
        Some(TypedAssignmentRefusal::InvalidContract)
    } else if matches!(refusal, Some(true)) {
        Some(TypedAssignmentRefusal::ExplicitRefusal)
    } else if matches!(class, Some(value) if value == "refused") {
        Some(TypedAssignmentRefusal::RefusedClass)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_candidate_name_rule(member_name, candidate_name, result)))]
pub fn assignment_candidate_name_matches(member_name: &str, candidate_name: &str) -> bool {
    member_name == candidate_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_receipt_authority_rule(annotations_match, spec_matches, result)))]
pub fn assignment_receipt_keeps_authority(annotations_match: bool, spec_matches: bool) -> bool {
    annotations_match && spec_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_refusal_input_rule(bytes, result)))]
pub fn refusal_input_allowed(bytes: usize) -> bool {
    bytes > 0 && bytes <= STDERR_LIMIT
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_output_rule(bytes, limit, result)))]
pub fn assignment_output_fits(bytes: usize, limit: usize) -> bool {
    bytes <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_detail_rule(stdout@, stderr@, result@)))]
pub fn assignment_detail<'a>(stdout: &'a [u8], stderr: &'a [u8]) -> &'a [u8] {
    if stderr.is_empty() && !stdout.is_empty() {
        stdout
    } else {
        stderr
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_secret_rule(key, bytes, result)))]
pub fn assignment_secret(key: &str, bytes: usize) -> bool {
    key != "CHRONO_SANDBOX_ID"
        && key != "CHRONO_RUNTIME_GENERATION"
        && key != "CHRONO_RUNTIME_HOME_IDENTITY"
        && bytes >= 6
}
