use cma_sandbox_domain::first_message_failure::*;
use cma_sandbox_domain::first_message_shape::{
    FirstMessageDelivery, FirstMessageFailureShape, FirstMessageShape,
};

const NOW: &str = "2027-01-02T12:30:00Z";
const LATER: &str = "2027-01-02T12:30:01Z";

fn failure(code: &str) -> FirstMessageShape<'_> {
    FirstMessageShape {
        state: FirstMessageDelivery::Failed,
        attempt: 0,
        recovery_generation: 0,
        fence_sequence: 0,
        dispatch_generation: 0,
        turn_sequence: None,
        dispatch_fenced_at: None,
        write_confirmed_at: None,
        execution_observed_at: None,
        completed_at: None,
        failed_at: Some(NOW),
        failure: Some(FirstMessageFailureShape {
            code,
            detail: "Retained failure",
            retryable: false,
            occurred_at: NOW,
        }),
    }
}

#[test]
fn every_retained_dispatch_field_prevents_runtime_loss_before_dispatch() {
    assert!(first_message_without_dispatch(&failure("runtime_lost")));
    for observed in [
        FirstMessageShape {
            dispatch_generation: 1,
            ..failure("runtime_lost")
        },
        FirstMessageShape {
            dispatch_fenced_at: Some(NOW),
            ..failure("runtime_lost")
        },
        FirstMessageShape {
            write_confirmed_at: Some(NOW),
            ..failure("runtime_lost")
        },
        FirstMessageShape {
            execution_observed_at: Some(NOW),
            ..failure("runtime_lost")
        },
    ] {
        assert!(!first_message_without_dispatch(&observed));
        assert!(!unattempted_runtime_loss(&observed));
    }
}

#[test]
fn runtime_loss_keeps_old_attempt_coordinates_and_requires_a_nonretryable_reason() {
    let mut row = FirstMessageShape {
        attempt: 2,
        recovery_generation: 1,
        fence_sequence: 8,
        turn_sequence: Some(9),
        failed_at: Some(LATER),
        ..failure("runtime_lost")
    };
    assert!(unattempted_runtime_loss(&row));
    row.failure.as_mut().unwrap().retryable = true;
    assert!(!unattempted_runtime_loss(&row));
    row.failure = None;
    assert!(!unattempted_runtime_loss(&row));
}

#[test]
fn common_refusal_cannot_close_an_attempted_message() {
    let mut row = failure("trigger_command_refused_before_dispatch");
    row.failed_at = Some(LATER);
    assert!(unattempted_common_failure(&row));
    row.attempt = 1;
    assert!(!unattempted_common_failure(&row));
    row.attempt = 0;
    row.recovery_generation = 1;
    assert!(!unattempted_common_failure(&row));
    assert!(!unattempted_common_failure(&failure("runtime_lost")));
}

#[test]
fn startup_refusal_needs_an_expected_code_and_identical_times() {
    for code in [
        "agent_startup_failed",
        "owner_budget_exhausted",
        "turn_budget_exhausted",
        "budget_unavailable",
        "platform_budget_exhausted",
        "session_capacity_unavailable",
    ] {
        let mut row = failure(code);
        assert!(unattempted_startup_failure(&row), "{code}");
        row.failed_at = Some(LATER);
        assert!(!unattempted_startup_failure(&row), "{code}");
        row.failed_at = None;
        assert!(!unattempted_startup_failure(&row), "{code}");
    }
    assert!(!unattempted_startup_failure(&failure("runtime_lost")));
}

#[test]
fn startup_publication_keeps_the_original_disposition_and_failure_fields() {
    let retained = failure("owner_budget_exhausted");
    assert!(matches!(
        first_message_startup_publication(&retained, LATER),
        FirstMessageStartupPublication::Retain,
    ));
    let queued = FirstMessageShape {
        state: FirstMessageDelivery::Queued,
        failed_at: None,
        failure: None,
        ..retained
    };
    let FirstMessageStartupPublication::Publish(state, failure) =
        first_message_startup_publication(&queued, LATER)
    else {
        panic!("a never-attempted queued record may fail startup");
    };
    assert_eq!(state, FirstMessageDelivery::Failed);
    assert_eq!(failure.code, "agent_startup_failed");
    assert_eq!(failure.detail, "Conversation startup failed before dispatch. Inspect the Agent failure; after repair, create a replacement Agent.");
    assert_eq!(failure.occurred_at, LATER);
    assert!(!failure.retryable);

    let attempted = FirstMessageShape {
        attempt: 1,
        ..queued
    };
    assert!(matches!(
        first_message_startup_publication(&attempted, LATER),
        FirstMessageStartupPublication::Refuse,
    ));
}
