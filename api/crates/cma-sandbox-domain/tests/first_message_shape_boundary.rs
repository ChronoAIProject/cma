use cma_sandbox_domain::first_message_shape::{
    valid_first_message_shape, FirstMessageDelivery, FirstMessageFailureShape, FirstMessageShape,
};

#[test]
fn first_message_delivery_shape_checks_undispatched_failures() {
    const BEFORE: &str = "2026-09-01T00:00:00Z";
    const AFTER: &str = "2026-09-01T00:00:01Z";
    for (code, recorded, occurred, attempt, expected) in [
        ("agent_startup_failed", BEFORE, BEFORE, 0, true),
        ("agent_startup_failed", BEFORE, AFTER, 0, false),
        ("agent_startup_failed", BEFORE, BEFORE, 1, false),
        ("turn_budget_exhausted", BEFORE, BEFORE, 0, true),
        ("runtime_lost", BEFORE, AFTER, 1, true),
        (
            "trigger_command_refused_before_dispatch",
            BEFORE,
            AFTER,
            0,
            true,
        ),
        ("other", BEFORE, BEFORE, 0, false),
    ] {
        let row = FirstMessageShape {
            state: FirstMessageDelivery::Failed,
            attempt,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            turn_sequence: None,
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: Some(recorded),
            failure: Some(FirstMessageFailureShape {
                code,
                detail: "detail",
                retryable: false,
                occurred_at: occurred,
            }),
        };
        assert_eq!(
            valid_first_message_shape(&row),
            expected,
            "{code}, {recorded}, {occurred}, {attempt}"
        );
    }
}

#[test]
fn first_message_input_keeps_bounds_and_digest_identity() {
    use cma_sandbox_domain::first_message_shape::{
        valid_first_message_format, valid_first_message_text, FirstMessageFormat,
        FirstMessageRecordView,
    };

    assert!(valid_first_message_text("é", 2));
    assert!(!valid_first_message_text("é", 1));
    assert!(!valid_first_message_text("\u{2003}", 3));
    let failure = FirstMessageFailureShape {
        code: "failure",
        detail: "the effect failed",
        retryable: false,
        occurred_at: "not an instant",
    };
    assert!(!valid_first_message_format(FirstMessageFormat::Failure(
        &failure
    )));
    assert!(valid_first_message_format(FirstMessageFormat::Failure(
        &FirstMessageFailureShape {
            occurred_at: "1970-01-01T00:00:00Z",
            ..failure
        }
    )));

    let mut record = FirstMessageRecordView {
        origin_key: "creation-key",
        text: "prompt",
        payload_sha256: "computed-fixture-digest",
        queued_at: "1970-01-01T00:00:00Z",
        delivery: FirstMessageShape {
            state: FirstMessageDelivery::Queued,
            attempt: 0,
            recovery_generation: 0,
            fence_sequence: 0,
            dispatch_generation: 0,
            turn_sequence: None,
            dispatch_fenced_at: None,
            write_confirmed_at: None,
            execution_observed_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
        },
    };
    assert!(valid_first_message_format(FirstMessageFormat::Record(
        &record,
        Some("computed-fixture-digest")
    )));
    assert!(!valid_first_message_format(FirstMessageFormat::Record(
        &record,
        Some("different-fixture-digest")
    )));
    assert!(!valid_first_message_format(FirstMessageFormat::Record(
        &record, None
    )));
    record.delivery.failed_at = Some("not an instant");
    assert!(!valid_first_message_format(FirstMessageFormat::Record(
        &record,
        Some("computed-fixture-digest")
    )));
}

#[test]
fn retained_failure_shape_keeps_all_evidence() {
    use cma_sandbox_domain::first_message_shape::same_first_message_failure;
    let evidence = FirstMessageFailureShape {
        code: "code",
        detail: "detail",
        retryable: false,
        occurred_at: "2026-09-01T00:00:00Z",
    };
    assert!(same_first_message_failure(&evidence, &evidence));
    for changed in [
        FirstMessageFailureShape { code: "other", ..evidence },
        FirstMessageFailureShape { detail: "other", ..evidence },
        FirstMessageFailureShape { retryable: true, ..evidence },
        FirstMessageFailureShape { occurred_at: "2026-09-01T00:00:01Z", ..evidence },
    ] {
        assert!(!same_first_message_failure(&evidence, &changed));
    }
}

#[test]
fn initial_shape_refuses_retained_dispatch_and_retry_evidence() {
    use cma_sandbox_domain::first_message_shape::valid_initial_first_message;
    let initial = || FirstMessageShape {
        state: FirstMessageDelivery::Queued,
        attempt: 0,
        recovery_generation: 0,
        fence_sequence: 0,
        dispatch_generation: 0,
        turn_sequence: None,
        dispatch_fenced_at: None,
        write_confirmed_at: None,
        execution_observed_at: None,
        completed_at: None,
        failed_at: None,
        failure: None,
    };
    assert!(valid_initial_first_message(&initial()));
    for changed in [
        FirstMessageShape { attempt: 1, ..initial() },
        FirstMessageShape { recovery_generation: 1, ..initial() },
        FirstMessageShape { fence_sequence: 1, ..initial() },
        FirstMessageShape { turn_sequence: Some(0), ..initial() },
        FirstMessageShape { dispatch_generation: 1, ..initial() },
        FirstMessageShape { state: FirstMessageDelivery::DispatchFenced, ..initial() },
    ] {
        assert!(!valid_initial_first_message(&changed));
    }
}
