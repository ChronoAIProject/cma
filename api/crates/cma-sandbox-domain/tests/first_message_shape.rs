use cma_sandbox_domain::first_message::{FirstMessageFailure, FirstMessageRecord};
use cma_sandbox_domain::first_message_shape::{
    valid_first_message_shape, FirstMessageDelivery, FirstMessageFailureShape, FirstMessageShape,
};

#[test]
fn retained_failure_equality_keeps_all_evidence() {
    let occurrence = "2026-09-01T00:00:00Z";
    let failure = FirstMessageFailure::new("runtime_lost", "lost", false, occurrence).unwrap();
    let mut original = FirstMessageRecord::new("origin", "message", occurrence).unwrap();
    original.fail_runtime_loss(occurrence.to_owned()).unwrap();
    original.failure = Some(failure.clone());

    assert_eq!(original, original.clone());
    for changed in [
        FirstMessageFailure {
            code: "turn_lost".to_owned(),
            ..failure.clone()
        },
        FirstMessageFailure {
            detail: "different".to_owned(),
            ..failure.clone()
        },
        FirstMessageFailure {
            retryable: true,
            ..failure.clone()
        },
        FirstMessageFailure {
            occurred_at: "2026-09-01T00:00:00+00:00".to_owned(),
            ..failure
        },
    ] {
        let mut observed = original.clone();
        observed.failure = Some(changed);
        assert_ne!(original, observed);
    }
}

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
fn initial_delivery_distinguishes_retained_retries() {
    use cma_sandbox_domain::first_message::FirstMessageRecord;
    let queued = FirstMessageRecord::new("key", "task", "2026-09-01T00:00:00Z").unwrap();
    assert!(queued.has_initial_delivery());
    for retry in [
        FirstMessageRecord {
            attempt: 1,
            ..queued.clone()
        },
        FirstMessageRecord {
            recovery_generation: 1,
            ..queued.clone()
        },
        FirstMessageRecord {
            fence_sequence: 1,
            ..queued.clone()
        },
        FirstMessageRecord {
            turn_sequence: Some(0),
            ..queued.clone()
        },
    ] {
        assert!(retry.validate().is_ok());
        assert!(!retry.has_initial_delivery());
    }
    for issued in [
        FirstMessageRecord {
            state: FirstMessageDelivery::DispatchFenced,
            ..queued.clone()
        },
        FirstMessageRecord {
            dispatch_generation: 1,
            ..queued.clone()
        },
        FirstMessageRecord {
            dispatch_fenced_at: Some("t".into()),
            ..queued.clone()
        },
        FirstMessageRecord {
            write_confirmed_at: Some("t".into()),
            ..queued.clone()
        },
        FirstMessageRecord {
            execution_observed_at: Some("t".into()),
            ..queued.clone()
        },
        FirstMessageRecord {
            completed_at: Some("t".into()),
            ..queued.clone()
        },
        FirstMessageRecord {
            failed_at: Some("t".into()),
            ..queued.clone()
        },
        FirstMessageRecord {
            failure: Some(cma_sandbox_domain::first_message::FirstMessageFailure {
                code: "failed".into(),
                detail: "failed".into(),
                retryable: false,
                occurred_at: "2026-09-01T00:00:00Z".into(),
            }),
            ..queued
        },
    ] {
        assert!(!issued.has_initial_delivery());
    }
}

fn unattempted() -> FirstMessageShape<'static> {
    FirstMessageShape {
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
    }
}

#[test]
fn every_attempt_field_marks_a_message_as_attempted() {
    use cma_sandbox_domain::first_message_shape::first_message_unattempted;

    const AT: Option<&str> = Some("2026-09-01T00:00:00Z");
    assert!(first_message_unattempted(&unattempted()));
    type Change = fn(&mut FirstMessageShape<'static>);
    let changes: [Change; 8] = [
        |row| row.attempt = 1,
        |row| row.recovery_generation = 1,
        |row| row.fence_sequence = 1,
        |row| row.dispatch_generation = 1,
        |row| row.turn_sequence = Some(0),
        |row| row.dispatch_fenced_at = AT,
        |row| row.write_confirmed_at = AT,
        |row| row.execution_observed_at = AT,
    ];
    for change in changes {
        let mut row = unattempted();
        change(&mut row);
        assert!(!first_message_unattempted(&row));
    }
}

#[test]
fn a_failed_startup_fails_a_queued_message_once() {
    use cma_sandbox_domain::first_message_shape::{
        first_message_startup_step, FirstMessageStartupStep as Step,
    };
    use FirstMessageDelivery::*;

    for (state, step) in [
        (Queued, Step::Fail),
        (Failed, Step::Retain),
        (DispatchFenced, Step::Refuse),
        (WriteConfirmed, Step::Refuse),
        (ExecutionObserved, Step::Refuse),
        (Completed, Step::Refuse),
        (RecoveryRequired, Step::Refuse),
    ] {
        let mut row = unattempted();
        row.state = state;
        assert_eq!(first_message_startup_step(&row), step, "{state:?}");
        row.attempt = 1;
        assert_eq!(first_message_startup_step(&row), Step::Refuse, "{state:?}");
    }
}

#[test]
fn a_stored_record_names_its_first_broken_part() {
    use cma_sandbox_domain::SandboxModelError;

    let at = "2026-09-01T00:00:00Z";
    let record = FirstMessageRecord::new("origin", "message", at).unwrap();
    assert_eq!(record.validate(), Ok(()));
    let format = Err(SandboxModelError::invalid_value(
        "agent.conversation.first_message",
    ));
    let state = Err(SandboxModelError::invalid_value(
        "agent.conversation.first_message.state",
    ));

    let mut changed_state = record.clone();
    changed_state.state = FirstMessageDelivery::Completed;
    assert_eq!(changed_state.validate(), state);
    let mut changed_text = changed_state;
    changed_text.text = "other message".into();
    assert_eq!(changed_text.validate(), format);
    let mut changed_time = record;
    changed_time.queued_at = "not an instant".into();
    assert_eq!(changed_time.validate(), format);
}
