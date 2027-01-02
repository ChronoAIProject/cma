use super::*;

#[test]
fn timestamp_custody() {
    assert!(capture_timestamp_shape(b"1970-01-01T00:00:00Z"));
    assert!(!capture_timestamp_shape(b"1970-01-01T00:00:60Z"));
    assert!(!capture_timestamp_shape(b"1970-01-01T00:00:00z"));
    assert!(!capture_timestamp_shape(b"1970-01-01T00:00:00.0Z"));
    assert!(!capture_timestamp_shape(b""));
}

#[test]
fn runtime_custody() {
    assert!(capture_runtime_texts_valid(&[]));
    assert!(capture_runtime_texts_valid(&[
        Some("runtime"),
        Some("version")
    ]));
    assert!(!capture_runtime_texts_valid(&[Some("runtime"), Some("")]));
    assert!(!capture_runtime_texts_valid(&[None, Some("version")]));
    assert!(capture_nonempty_text(Some("retained-runtime")));
    assert!(!capture_nonempty_text(Some("")));
    assert!(!capture_nonempty_text(None));
    assert!(capture_runtime_generation(Some(i64::MAX)));
    assert!(!capture_runtime_generation(Some(0)));
    assert!(capture_runtime_generation(None));
    assert!(matches!(
        plan_capture_boot(CaptureBoot::Absent, None),
        CaptureBootPlan::Accept
    ));
    assert!(matches!(
        plan_capture_boot(CaptureBoot::Text("boot"), Some(3)),
        CaptureBootPlan::Check("boot")
    ));
    assert!(matches!(
        plan_capture_boot(CaptureBoot::Text("boot"), None),
        CaptureBootPlan::Refuse
    ));
    assert!(matches!(
        plan_capture_boot(CaptureBoot::Invalid, Some(3)),
        CaptureBootPlan::Refuse
    ));
    assert!(valid_capture_runtime_field("provision_generation"));
    assert!(!valid_capture_runtime_field("provisionGeneration"));
}

#[test]
fn work_custody() {
    use CaptureFieldValue::*;
    assert!(capture_grant_fields_valid::<()>(&[
        ("grant", Other),
        ("scope", Other)
    ]));
    assert!(!capture_grant_fields_valid::<()>(&[
        ("grant", Other),
        ("token_generation", Number(-1))
    ]));
    assert!(!capture_grant_fields_valid::<()>(&[
        ("foreign", Other),
        ("grant", Other)
    ]));
    assert!(capture_recovery_fields_valid(
        &[("expected_scope", Other), ("admitted", Document(true))],
        |value| value,
    ));
    assert!(!capture_recovery_fields_valid(
        &[("expected_scope", Other), ("admitted", Document(false))],
        |value| value,
    ));
    assert!(!capture_recovery_fields_valid(
        &[
            ("previous_token_generation", Number(-1)),
            ("admitted", Document(true))
        ],
        |value| value,
    ));
    assert!(matches!(
        plan_capture_work_field("execution", CaptureFieldValue::Document(11)),
        CaptureWorkField::Execution(11)
    ));
    assert!(matches!(
        plan_capture_work_field::<()>("execution", CaptureFieldValue::Null),
        CaptureWorkField::Accept
    ));
    assert!(matches!(
        plan_capture_work_field::<()>("authority_protocol", CaptureFieldValue::Text("legacy")),
        CaptureWorkField::Refuse
    ));
    assert!(valid_capture_execution(
        3,
        Some(0),
        Some(1),
        Some(4_294_967_295)
    ));
    assert!(!valid_capture_execution(
        4,
        Some(0),
        Some(1),
        Some(4_294_967_295)
    ));
    assert!(!valid_capture_execution(
        3,
        Some(0),
        Some(1),
        Some(4_294_967_296)
    ));
    assert!(matches!(
        plan_capture_recovery_field("admitted", CaptureFieldValue::Document(7)),
        CaptureRecoveryField::VerifyAuthority(7)
    ));
    assert!(matches!(
        plan_capture_recovery_field::<()>(
            "previous_token_generation",
            CaptureFieldValue::Number(-1)
        ),
        CaptureRecoveryField::Refuse
    ));
    assert!(valid_capture_grant_field::<()>(
        "token_generation",
        CaptureFieldValue::Null
    ));
    assert!(!valid_capture_grant_field::<()>(
        "token_generation",
        CaptureFieldValue::Number(-1)
    ));
}

#[test]
fn authority_custody() {
    assert!(capture_keys_known(
        &["operation_id", "generation"],
        CaptureKeySet::Authority
    ));
    assert!(!capture_keys_known(
        &["operation_id", "runtime"],
        CaptureKeySet::Authority
    ));
    assert!(capture_keys_known(
        &["authority", "work"],
        CaptureKeySet::Hold
    ));
    assert!(!capture_keys_known(
        &["foreign", "work"],
        CaptureKeySet::Hold
    ));
    assert!(!capture_keys_known(
        &["runtime_id", "new_field"],
        CaptureKeySet::Runtime
    ));
    assert!(capture_byte_array(&[Some(0), Some(255)], 2));
    assert!(!capture_byte_array(&[Some(0), Some(255)], 1));
    assert!(!capture_byte_array(&[Some(256)], 1));
    assert!(!capture_byte_array(&[None], 1));
    assert!(valid_capture_hold_key("checkpoint_epoch"));
    assert!(!valid_capture_hold_key("writer_resume_token"));
    assert!(valid_capture_authority_key("writer_resume_token"));
    assert!(!valid_capture_authority_key("checkpoint_epoch"));
    assert!(capture_retirement_array_budget(32));
    assert!(!capture_retirement_array_budget(33));
    let scope = [Some(0); 32];
    let grant = [Some(255); 16];
    assert!(valid_capture_retirement_scope(Some(&scope), Some(0)));
    assert!(!valid_capture_retirement_scope(Some(&grant), Some(0)));
    assert!(!valid_capture_retirement_scope(None, Some(0)));
    assert!(valid_capture_retirement_grant(
        Some(&grant),
        Some(&scope),
        Some(0)
    ));
    assert!(!valid_capture_retirement_grant(
        Some(&scope),
        Some(&grant),
        Some(0)
    ));
    assert!(!valid_capture_retirement_grant(
        Some(&grant),
        Some(&scope),
        Some(-1)
    ));
}

#[test]
fn retirement_authority_checks_header_before_fields() {
    use CaptureFieldValue::*;
    let grant = [Some(1); 16];
    let scope = [Some(2); 32];
    assert!(!capture_retirement_authority_valid::<(), _>(
        Some(&grant),
        Some(&scope),
        Some(-1),
        || panic!("a refused header must not project authority fields"),
    ));
    assert!(capture_retirement_authority_valid::<(), _>(
        Some(&grant),
        Some(&scope),
        Some(0),
        || vec![("grant", Other), ("token_generation", Number(0))],
    ));
    assert!(!capture_retirement_authority_valid::<(), _>(
        Some(&grant),
        Some(&scope),
        Some(0),
        || vec![("grant", Other), ("foreign", Other)],
    ));
}

#[test]
fn retirement_recovery_checks_header_before_authority() {
    use CaptureFieldValue::*;
    let scope = [Some(2); 32];
    let projected = || vec![("expected_scope", Other), ("admitted", Document(true))];
    assert!(!capture_retirement_recovery_valid(
        None,
        Some(0),
        || panic!("a refused header must not project recovery fields"),
        |admitted: bool| admitted,
    ));
    assert!(capture_retirement_recovery_valid(
        Some(&scope),
        Some(0),
        projected,
        |admitted| admitted,
    ));
    assert!(!capture_retirement_recovery_valid(
        Some(&scope),
        Some(0),
        projected,
        |admitted| !admitted,
    ));
    assert!(!capture_retirement_recovery_valid(
        Some(&scope),
        Some(0),
        || vec![("previous_token_generation", Number(-1)), ("admitted", Document(true))],
        |_| panic!("a refused field must not validate later authority"),
    ));
}

#[test]
fn capture_runtime_checks_original_inputs_in_order() {
    let identity = [Some("runtime"), Some("version")];
    assert!(capture_runtime_valid(
        &identity,
        Some(1),
        CaptureBoot::Text(&"a".repeat(32)),
        || true,
        || vec!["runtime_id", "bound_at"]
    ));
    assert!(!capture_runtime_valid(
        &[None, Some("version")],
        None,
        CaptureBoot::Absent,
        || panic!("missing identity must not check the timestamp"),
        Vec::new
    ));
    for (generation, boot, timestamp) in [
        (Some(1), CaptureBoot::Absent, false),
        (Some(0), CaptureBoot::Absent, true),
        (None, CaptureBoot::Text("missing-generation"), true),
        (Some(1), CaptureBoot::Invalid, true),
    ] {
        assert!(!capture_runtime_valid(
            &identity,
            generation,
            boot,
            || timestamp,
            || panic!("a refused runtime must not project its keys")
        ));
    }
    assert!(!capture_runtime_valid(
        &identity,
        None,
        CaptureBoot::Absent,
        || true,
        || vec!["runtime_id", "foreign"]
    ));
}

#[test]
fn capture_release_checks_original_authority_in_order() {
    let operation = "sandbox-lifecycle-v1:sandbox:3";
    let expected = || operation.to_owned();
    assert!(capture_release_authority_valid(
        3,
        Some(4),
        operation,
        expected,
        || true,
        || vec!["operation_id", "generation", "requested_at"]
    ));
    assert!(!capture_release_authority_valid(
        3,
        Some(3),
        operation,
        || panic!("a refused generation must not render the operation"),
        || true,
        Vec::new
    ));
    assert!(!capture_release_authority_valid(
        3,
        Some(4),
        "unrelated",
        expected,
        || panic!("a refused operation must not check the timestamp"),
        Vec::new
    ));
    assert!(!capture_release_authority_valid(
        3,
        Some(4),
        operation,
        expected,
        || false,
        || panic!("a refused timestamp must not project its keys")
    ));
    assert!(!capture_release_authority_valid(
        3,
        Some(4),
        operation,
        expected,
        || true,
        || vec!["operation_id", "foreign"]
    ));
}
#[test]
fn release_token_stops_reading_at_the_first_refusal() {
    use std::cell::Cell;
    use CaptureReleaseRead as Read;
    use CaptureReleaseRefusal as Refusal;
    use CaptureReleaseValue as Value;

    for (fault, reads) in [
        (Refusal::HoldKeys, 0),
        (Refusal::Authority, 1),
        (Refusal::GenerationField, 2),
        (Refusal::OperationField, 3),
        (Refusal::AuthorityGeneration, 4),
        (Refusal::Operation, 5),
        (Refusal::Timestamp, 6),
        (Refusal::AuthorityKeys, 7),
        (Refusal::ResumeField, 8),
        (Refusal::ResumeGeneration, 8),
        (Refusal::TokenField, 9),
        (Refusal::TokenMismatch, 9),
    ] {
        let completed = Cell::new(0);
        let keys = if fault == Refusal::HoldKeys { ["foreign"] } else { ["authority"] };
        let result = resolve_capture_release_token(&keys, |request| {
            let step = completed.get();
            completed.set(step + 1);
            match (step, request) {
                (0, Read::Authority) if fault == Refusal::Authority => Value::Unavailable,
                (0, Read::Authority) => Value::Authority(7),
                (1, Read::Generation(7)) if fault == Refusal::GenerationField => Value::Integer(None),
                (1, Read::Generation(7)) => Value::Integer(Some(3)),
                (2, Read::Operation(7)) if fault == Refusal::OperationField => Value::Text(Some("")),
                (2, Read::Operation(7)) => Value::Text(Some("operation")),
                (3, Read::NextAuthority) if fault == Refusal::AuthorityGeneration => Value::Integer(Some(3)),
                (3, Read::NextAuthority) => Value::Integer(Some(4)),
                (4, Read::ExpectedOperation(3)) if fault == Refusal::Operation => Value::ExpectedOperation("foreign".into()),
                (4, Read::ExpectedOperation(3)) => Value::ExpectedOperation("operation".into()),
                (5, Read::Timestamp(7)) => Value::Timestamp(fault != Refusal::Timestamp),
                (6, Read::AuthorityKeys(7)) if fault == Refusal::AuthorityKeys => Value::AuthorityKeys(vec!["foreign"]),
                (6, Read::AuthorityKeys(7)) => Value::AuthorityKeys(vec!["operation_id"]),
                (7, Read::ResumeGeneration(7)) if fault == Refusal::ResumeField => Value::Resume(Some(Err(()))),
                (7, Read::ResumeGeneration(7)) if fault == Refusal::ResumeGeneration => Value::Resume(Some(Ok(-1))),
                (7, Read::ResumeGeneration(7)) => Value::Resume(Some(Ok(2))),
                (8, Read::Token { authority: 7, operation: "operation", resumed: Some(2) }) => {
                    if fault == Refusal::TokenField {
                        Value::Unavailable
                    } else {
                        Value::Token("actual", "expected".into())
                    }
                }
                _ => panic!("unexpected release token read at step {step} for {fault:?}"),
            }
        });
        assert_eq!(result, Err(fault));
        assert_eq!(completed.get(), reads, "{fault:?}");
    }
}
