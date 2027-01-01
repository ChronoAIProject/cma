use cma_core_store::agent_log_codec::turn::LogEvent;
use cma_core_store::agent_output_telemetry::{
    command_started, count_commands, inherit_commands, observe, rules::*,
    terminal::conversation_result,
};
use layer2_core::sandbox::AgentConversationError;
use layer3_adapter::terminal_observation::Outcome;

const NAMES: TerminalOutcomes<&str> = TerminalOutcomes {
    recorded: "recorded",
    unknown_commit: "unknown commit",
    unavailable: "unavailable",
    owner_changed: "owner changed",
    target_changed: "target changed",
    aborted: "aborted",
};

fn refused(seen: [bool; 4]) -> RecordRefusal {
    let [unavailable, stale_generation, capacity, target_changed] = seen;
    record_refusal(RefusalEvidence {
        unavailable,
        stale_generation,
        capacity,
        target_changed,
    })
}

#[test]
fn every_recorder_refusal_keeps_its_terminal_name() {
    for (error, expected) in [
        (
            AgentConversationError::Unavailable("down".into()),
            Outcome::Unavailable,
        ),
        (
            AgentConversationError::StaleGeneration,
            Outcome::OwnerChanged,
        ),
        (AgentConversationError::NotFound, Outcome::TargetChanged),
        (
            AgentConversationError::InvalidState("closed"),
            Outcome::TargetChanged,
        ),
        (AgentConversationError::CapacityExceeded, Outcome::Aborted),
        (
            AgentConversationError::Corrupt("row".into()),
            Outcome::Aborted,
        ),
        (
            AgentConversationError::ReopenOutputDiscontinuity,
            Outcome::Aborted,
        ),
    ] {
        assert_eq!(conversation_result(&error), expected, "{error}");
    }
}

#[test]
fn known_refusals_are_told_apart_in_order() {
    assert_eq!(
        refused([true, true, true, true]),
        RecordRefusal::Unavailable
    );
    assert_eq!(
        refused([false, true, true, true]),
        RecordRefusal::StaleGeneration
    );
    assert_eq!(refused([false, false, true, true]), RecordRefusal::Capacity);
    assert_eq!(
        refused([false, false, false, true]),
        RecordRefusal::TargetChanged
    );
    assert_eq!(refused([false; 4]), RecordRefusal::Other);
}

#[test]
fn attempts_keep_their_five_labels() {
    assert_eq!(attempt_name(None), "recorded");
    for (refusal, name) in [
        (RecordRefusal::Unavailable, "unavailable"),
        (RecordRefusal::StaleGeneration, "stale_generation"),
        (RecordRefusal::Capacity, "capacity"),
        (RecordRefusal::TargetChanged, "rejected"),
        (RecordRefusal::Other, "rejected"),
    ] {
        assert_eq!(attempt_name(Some(refusal)), name);
    }
}

#[test]
fn a_refusal_uses_the_callers_name() {
    assert_eq!(
        refusal_outcome(RecordRefusal::Unavailable, NAMES),
        "unavailable"
    );
    assert_eq!(
        refusal_outcome(RecordRefusal::StaleGeneration, NAMES),
        "owner changed"
    );
    assert_eq!(
        refusal_outcome(RecordRefusal::TargetChanged, NAMES),
        "target changed"
    );
    assert_eq!(refusal_outcome(RecordRefusal::Capacity, NAMES), "aborted");
    assert_eq!(refusal_outcome(RecordRefusal::Other, NAMES), "aborted");
}

#[test]
fn an_unknown_commit_stays_visible_until_the_turn_is_closed() {
    let unavailable = Some(RecordRefusal::Unavailable);
    assert_eq!(terminal_outcome(true, unavailable, true, NAMES), "recorded");
    assert_eq!(
        terminal_outcome(false, unavailable, true, NAMES),
        "unknown commit"
    );
    assert_eq!(
        terminal_outcome(false, unavailable, false, NAMES),
        "unavailable"
    );
    let stale = Some(RecordRefusal::StaleGeneration);
    assert_eq!(terminal_outcome(false, stale, true, NAMES), "owner changed");
    assert_eq!(terminal_outcome(false, None, true, NAMES), "target changed");
}

#[test]
fn a_retry_is_named_after_an_unknown_commit() {
    assert_eq!(retry_outcome(true, NAMES), "unknown commit");
    assert_eq!(retry_outcome(false, NAMES), "unavailable");
}

#[test]
fn retries_are_counted_to_the_limit_and_keep_an_unknown_commit() {
    let first = record_retry(RetryRecord::default(), true);
    assert_eq!((first.count, first.unknown_commit), (1, true));
    let second = record_retry(first, false);
    assert_eq!((second.count, second.unknown_commit), (2, true));
    let full = RetryRecord {
        count: u16::MAX,
        unknown_commit: false,
    };
    assert_eq!(record_retry(full, false), full);
}

#[test]
fn the_first_known_time_is_kept() {
    assert_eq!(first_known(Some(1), Some(2)), Some(1));
    assert_eq!(first_known(None, Some(2)), Some(2));
    assert_eq!(first_known::<u8>(None, None), None);
}

#[test]
fn a_confirmation_time_needs_a_closed_turn() {
    assert_eq!(published_confirmation(true, Some(7)), Some(7));
    assert_eq!(published_confirmation(false, Some(7)), None);
}

#[test]
fn an_observation_needs_an_observer_and_an_identity() {
    assert_eq!(
        observed_update(Some("observer"), Some(3)),
        Some(("observer", 3))
    );
    assert_eq!(observed_update(Some("observer"), None::<u8>), None);
    assert_eq!(observed_update(None::<&str>, Some(3)), None);
}

#[test]
fn the_first_event_that_ends_the_turn_closes_it() {
    let events = [
        LogEvent::TurnStarted(4),
        LogEvent::Stopped,
        LogEvent::TurnFailed(4),
        LogEvent::TurnCompleted(5),
    ];
    assert_eq!(closing_entry(true, &events), Some((2, 4)));
    assert_eq!(closing_entry(false, &events), None);
    assert_eq!(closing_entry(true, &events[..2]), None);
    assert_eq!(
        closing_entry(true, &[LogEvent::TurnInterrupted(6)]),
        Some((0, 6))
    );
}

#[tokio::test]
async fn an_attempt_returns_its_result_and_keeps_its_commands_to_itself() {
    let (result, outside) = count_commands(async {
        command_started();
        observe(async {
            command_started();
            Err::<(), _>(AgentConversationError::CapacityExceeded)
        })
        .await
    })
    .await;
    assert!(matches!(
        result,
        Err(AgentConversationError::CapacityExceeded)
    ));
    assert_eq!(outside, 1);
}

#[tokio::test]
async fn spawned_work_keeps_the_attempt_of_its_caller() {
    let ((), counted) = count_commands(async {
        command_started();
        tokio::spawn(inherit_commands(async { command_started() }))
            .await
            .unwrap();
        // A plain task does not belong to the attempt.
        tokio::spawn(async { command_started() }).await.unwrap();
    })
    .await;
    assert_eq!(counted, 2);

    // Work that no attempt observes runs as it is.
    let answer = tokio::spawn(inherit_commands(async {
        command_started();
        7
    }));
    assert_eq!(answer.await.unwrap(), 7);
}
