verus! {

pub open spec fn assignment_authority_rule(
    observed: (&str, &str, &str), expected: (&str, &str, &str), result: bool,
) -> bool {
    result == (observed.0@ == expected.0@ && observed.1@ == expected.1@ && observed.2@ == expected.2@)
}

pub open spec fn assignment_label_rule(observed: Option<&str>, expected: Option<&str>, result: bool) -> bool {
    result == (match (observed, expected) {
        (Some(observed), Some(expected)) => observed@ == expected@,
        (None, None) => true,
        _ => false,
    })
}

pub open spec fn assignment_annotations_rule(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (Option<&str>, Option<&str>, Option<&str>), result: bool,
) -> bool {
    result == (assignment_label_rule(observed.0, expected.0, true)
        && assignment_label_rule(observed.1, expected.1, true)
        && assignment_label_rule(observed.2, expected.2, true))
}

pub open spec fn assignment_success_rule(status: Option<&str>, result: bool) -> bool {
    result == match status { Some(value) => value@ == "Success"@, None => false }
}

pub open spec fn assignment_exit_cause_rule(reason: Option<&str>, result: bool) -> bool {
    result == match reason { Some(value) => value@ == "ExitCode"@, None => false }
}

pub open spec fn assignment_exit_rule(
    status: Option<&str>, reason: Option<&str>, code: Option<i32>, result: Option<i32>,
) -> bool {
    result == (match (status, reason, code) {
        (Some(status), Some(reason), Some(code))
            if status@ == "Failure"@ && reason@ == "NonZeroExitCode"@ && 1 <= code <= 127 => Some(code),
        _ => None,
    })
}

pub open spec fn assignment_refusal_kind_rule(
    error: Option<&str>, refusal: Option<bool>, contract: Option<&str>, class: Option<&str>,
    result: Option<TypedAssignmentRefusal>,
) -> bool {
    let has_error = match error { Some(error) => error@.len() > 0, None => false };
    result == (if !has_error || refusal == Some(false) {
        None
    } else if match contract { Some(value) => value@ == "invalid"@, None => false } {
        Some(TypedAssignmentRefusal::InvalidContract)
    } else if refusal == Some(true) {
        Some(TypedAssignmentRefusal::ExplicitRefusal)
    } else if match class { Some(value) => value@ == "refused"@, None => false } {
        Some(TypedAssignmentRefusal::RefusedClass)
    } else {
        None
    })
}

pub open spec fn assignment_candidate_name_rule(member_name: &str, candidate_name: &str, result: bool) -> bool {
    result <==> member_name@ == candidate_name@
}

pub open spec fn assignment_receipt_authority_rule(annotations_match: bool, spec_matches: bool, result: bool) -> bool {
    result <==> annotations_match && spec_matches
}

pub open spec fn assignment_refusal_input_rule(bytes: usize, result: bool) -> bool {
    result == (1 <= bytes <= STDERR_LIMIT)
}

pub open spec fn assignment_output_rule(bytes: usize, limit: usize, result: bool) -> bool {
    result == (bytes <= limit)
}

pub open spec fn assignment_detail_rule(stdout: Seq<u8>, stderr: Seq<u8>, result: Seq<u8>) -> bool {
    result == if stderr.len() == 0 && stdout.len() > 0 { stdout } else { stderr }
}

pub open spec fn assignment_secret_rule(key: &str, bytes: usize, result: bool) -> bool {
    result == (6 <= bytes
        && key@ != "CHRONO_SANDBOX_ID"@
        && key@ != "CHRONO_RUNTIME_GENERATION"@
        && key@ != "CHRONO_RUNTIME_HOME_IDENTITY"@)
}

}
