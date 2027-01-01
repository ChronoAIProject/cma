use cma_sandbox_adapter::assignment_policy::*;

#[test]
fn assignment_checks_authority_fields_without_defaulting() {
    let expected = ("sandbox", "uid", "pod");
    assert!(assignment_authority(expected, expected));
    for observed in [
        ("foreign", "uid", "pod"),
        ("sandbox", "foreign", "pod"),
        ("sandbox", "uid", "foreign"),
    ] {
        assert!(!assignment_authority(observed, expected));
    }
    let expected = (Some("logical"), Some("2"), Some("home"));
    assert!(assignment_annotations_match(expected, expected));
    for observed in [
        (None, Some("2"), Some("home")),
        (Some("logical"), Some("3"), Some("home")),
        (Some("logical"), Some("2"), Some("foreign")),
    ] {
        assert!(!assignment_annotations_match(observed, expected));
    }
    assert!(assignment_label_matches(None, None));
    assert!(assignment_label_matches(Some("exact"), Some("exact")));
    assert!(!assignment_label_matches(None, Some("exact")));
    assert!(!assignment_label_matches(Some("foreign"), Some("exact")));
}

#[test]
fn assignment_keeps_typed_refusal_and_size_edges() {
    assert!(assignment_success(Some("Success")));
    assert!(!assignment_success(Some("Failure")));
    assert!(!assignment_success(None));
    assert!(is_exit_code_cause(Some("ExitCode")));
    assert!(!is_exit_code_cause(Some("Other")));
    for (status, reason, code, expected) in [
        ("Failure", "NonZeroExitCode", 0, None),
        ("Failure", "NonZeroExitCode", 1, Some(1)),
        ("Failure", "NonZeroExitCode", 127, Some(127)),
        ("Failure", "NonZeroExitCode", 128, None),
        ("Success", "NonZeroExitCode", 1, None),
        ("Failure", "Other", 1, None),
    ] {
        assert_eq!(
            assignment_refusal_exit(Some(status), Some(reason), Some(code)),
            expected
        );
    }
    assert_eq!(
        assignment_refusal_kind(Some("error"), Some(false), Some("invalid"), Some("refused")),
        None
    );
    assert_eq!(
        assignment_refusal_kind(Some("error"), Some(true), Some("invalid"), Some("refused")),
        Some(TypedAssignmentRefusal::InvalidContract)
    );
    assert_eq!(
        assignment_refusal_kind(Some("error"), Some(true), None, Some("refused")),
        Some(TypedAssignmentRefusal::ExplicitRefusal)
    );
    assert_eq!(
        assignment_refusal_kind(Some("error"), None, None, Some("refused")),
        Some(TypedAssignmentRefusal::RefusedClass)
    );
    for error in [None, Some("")] {
        assert_eq!(
            assignment_refusal_kind(error, Some(true), Some("invalid"), Some("refused")),
            None,
        );
    }
    assert!(!refusal_input_allowed(0));
    assert!(refusal_input_allowed(4096));
    assert!(!refusal_input_allowed(4097));
    assert!(assignment_output_fits(1024, 1024));
    assert!(!assignment_output_fits(1025, 1024));
    assert_eq!(assignment_detail(b"a", b"b"), b"b");
    assert_eq!(assignment_detail(b"a", b""), b"a");
    assert!(!assignment_secret("SECRET", 5));
    assert!(assignment_secret("SECRET", 6));
    for key in [
        "CHRONO_SANDBOX_ID",
        "CHRONO_RUNTIME_GENERATION",
        "CHRONO_RUNTIME_HOME_IDENTITY",
    ] {
        assert!(!assignment_secret(key, 64));
    }
}

#[test]
fn assignment_receipt_keeps_both_observations_and_the_speculative_name() {
    assert!(assignment_receipt_keeps_authority(true, true));
    assert!(!assignment_receipt_keeps_authority(false, true));
    assert!(!assignment_receipt_keeps_authority(true, false));
    assert!(assignment_candidate_name_matches("pod", "pod"));
    assert!(!assignment_candidate_name_matches("pod", "other"));
}
