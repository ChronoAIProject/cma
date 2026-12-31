use super::agent_log::{entry, Entry};
use cma_conversation_domain::agent_log_event::AgentLogEvent;
use cma_conversation_domain::task_activity::{
    from_log, is_task_activity, task_activity_event, task_evidence_valid, TaskActivityEvent,
    TaskActivityEvidence, TaskActivityOwner, TASK_ACTIVITY_TYPES,
};
use cma_types::AgentId;

struct Owner(AgentId, u64);

impl TaskActivityOwner for Owner {
    fn agent_id(&self) -> &AgentId {
        &self.0
    }

    fn last_sequence(&self) -> u64 {
        self.1
    }
}

fn owner(last_sequence: u64) -> Owner {
    Owner(AgentId("agt_log".into()), last_sequence)
}

fn latest(last_sequence: u64, entries: &[Entry]) -> Option<String> {
    from_log(&owner(last_sequence), entries)
}

#[test]
fn recorded_types_keep_their_meaning_for_task_activity() {
    for name in TASK_ACTIVITY_TYPES {
        assert!(is_task_activity(task_activity_event(name)), "{name}");
    }
    assert_eq!(
        task_activity_event("turn_started"),
        TaskActivityEvent::TurnStarted
    );
    for name in ["turn_completed", "turn_failed", "turn_interrupted"] {
        assert_eq!(task_activity_event(name), TaskActivityEvent::TurnFinished);
    }
    assert_eq!(
        task_activity_event("tool_output_reported"),
        TaskActivityEvent::Step
    );
    assert_eq!(
        task_activity_event("conversation_gap"),
        TaskActivityEvent::Gap
    );
    for name in ["", "Turn_started", "turn_started ", "stopped"] {
        assert_eq!(task_activity_event(name), TaskActivityEvent::Unlisted);
        assert!(!is_task_activity(task_activity_event(name)));
    }
    assert!(!is_task_activity(TaskActivityEvent::Gap));
    for event in [
        AgentLogEvent::Stopped,
        AgentLogEvent::Deleted,
        AgentLogEvent::Other,
    ] {
        assert!(TaskActivityEvidence::from_entry(&entry(1, event)).is_none());
    }
    for (event, name, turn) in [
        (AgentLogEvent::OwnerMessage, "owner_message", None),
        (AgentLogEvent::AgentMessage, "agent_message", None),
        (
            AgentLogEvent::TurnStarted { turn_sequence: 7 },
            "turn_started",
            Some(7),
        ),
        (
            AgentLogEvent::TurnCompleted { turn_sequence: 7 },
            "turn_completed",
            Some(7),
        ),
        (
            AgentLogEvent::TurnFailed { turn_sequence: 7 },
            "turn_failed",
            Some(7),
        ),
        (
            AgentLogEvent::TurnInterrupted { turn_sequence: 7 },
            "turn_interrupted",
            Some(7),
        ),
        (
            AgentLogEvent::ApprovalRequested { approval_id: "a" },
            "approval_requested",
            None,
        ),
        (
            AgentLogEvent::ApprovalResolved { approval_id: "a" },
            "approval_resolved",
            None,
        ),
        (AgentLogEvent::ToolCallStarted, "tool_call_started", None),
        (AgentLogEvent::ToolCallUpdated, "tool_call_updated", None),
        (
            AgentLogEvent::ToolOutputReported,
            "tool_output_reported",
            None,
        ),
        (AgentLogEvent::ConversationGap, "conversation_gap", None),
    ] {
        let kind = TaskActivityEvidence::from_entry(&entry(9, event))
            .unwrap()
            .kind;
        assert_eq!((kind.event_type.as_str(), kind.turn_sequence), (name, turn));
    }
}

#[test]
fn evidence_belongs_to_the_agent_and_its_committed_history() {
    let step = entry(3, AgentLogEvent::AgentMessage);
    let evidence = TaskActivityEvidence::from_entry(&step).unwrap();
    assert!(evidence.valid_for(&owner(3)));
    assert!(!evidence.valid_for(&owner(2)));
    assert!(!evidence.valid_for(&Owner(AgentId("agt_other".into()), 3)));
    let unreadable = Entry {
        at: "yesterday".into(),
        ..step
    };
    assert!(!TaskActivityEvidence::from_entry(&unreadable)
        .unwrap()
        .valid_for(&owner(3)));
    assert!(!task_evidence_valid(true, 0, 3, true));
    assert_eq!(latest(3, &[unreadable]), None);
}

#[test]
fn activity_time_needs_a_complete_turn_without_a_later_gap() {
    let started =
        |sequence, turn_sequence| entry(sequence, AgentLogEvent::TurnStarted { turn_sequence });
    let completed =
        |sequence, turn_sequence| entry(sequence, AgentLogEvent::TurnCompleted { turn_sequence });
    let gap = |sequence| entry(sequence, AgentLogEvent::ConversationGap);
    let step = entry(4, AgentLogEvent::ToolCallUpdated);
    assert_eq!(latest(9, &[]), None);
    assert_eq!(
        latest(9, std::slice::from_ref(&step)),
        Some(step.at.clone())
    );
    assert_eq!(latest(9, &[gap(3), step.clone()]), Some(step.at.clone()));
    assert_eq!(latest(9, &[step.clone(), gap(5)]), None);
    assert_eq!(latest(4, &[step.clone(), gap(5)]), Some(step.at.clone()));

    assert_eq!(latest(9, &[started(2, 2)]), Some(started(2, 2).at));
    assert_eq!(latest(9, &[started(2, 1)]), None);
    assert_eq!(
        latest(9, &[started(2, 2), completed(6, 2)]),
        Some(completed(6, 2).at)
    );
    assert_eq!(latest(9, &[started(2, 2), completed(6, 3)]), None);
    assert_eq!(latest(9, &[completed(6, 2)]), None);
    assert_eq!(
        latest(9, &[gap(1), started(2, 2), completed(6, 2)]),
        Some(completed(6, 2).at)
    );
    assert_eq!(latest(9, &[started(2, 2), gap(4), completed(6, 2)]), None);

    let finished = TaskActivityEvidence::from_entry(&completed(6, 2)).unwrap();
    let start = TaskActivityEvidence::from_entry(&started(2, 2)).unwrap();
    let own = TaskActivityEvidence::from_entry(&started(6, 6)).unwrap();
    assert_eq!(
        finished.timestamp(&owner(9), Some(&start), None),
        Some("2026-12-31T00:00:06Z")
    );
    assert_eq!(finished.timestamp(&owner(9), Some(&own), None), None);
    assert_eq!(
        finished.timestamp(&owner(9), Some(&start), Some(&start)),
        None
    );
}
