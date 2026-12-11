use super::prepare_parked_agent;
use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentOperationFailure, AgentOperationIntent, AgentOperationRecord,
    AgentStatus, FirstMessageDelivery, FirstMessageRecord,
};

const AT: &str = "2026-11-01T00:00:00Z";

fn agent() -> Agent {
    ready_agent(&active_sandbox("sbx_park"), "agt_park")
}

fn unresolved() -> AgentOperationRecord {
    let payload_sha256 = "a".repeat(64);
    let intent = AgentOperationIntent::SendMessage { payload_sha256 };
    AgentOperationRecord::new(1, 1, 1, intent, AT.into()).unwrap()
}

fn parked_from(from: AgentStatus) -> AgentLogKind {
    AgentLogKind::StatusChanged {
        from,
        to: AgentStatus::Paused,
    }
}

#[test]
fn parking_forgets_a_write_the_outgoing_runtime_cannot_report() {
    for ambiguous in [false, true] {
        let mut agent = agent();
        let mut operation = unresolved();
        if ambiguous {
            let failure =
                AgentOperationFailure::new("input_write_ambiguous", "the link closed", AT).unwrap();
            operation.require_recovery(failure).unwrap();
        }
        agent.conversation.operation = Some(operation);

        let parked = prepare_parked_agent(&agent, AT).unwrap();

        assert_eq!(
            parked.agent.conversation.operation, None,
            "a parked Agent must not keep a write that blocks dispatch"
        );
        assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
        assert_eq!(
            parked.agent.conversation.last_seq,
            agent.conversation.last_seq + 1
        );
    }
}

#[test]
fn parking_leaves_a_settled_write_as_it_is() {
    let mut agent = agent();
    let mut operation = unresolved();
    operation.mark_write_confirmed(AT.into()).unwrap();
    agent.conversation.operation = Some(operation.clone());

    let parked = prepare_parked_agent(&agent, AT).unwrap();

    assert_eq!(parked.agent.conversation.operation, Some(operation));
    assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
}

#[test]
fn parking_fails_a_first_message_the_outgoing_runtime_cannot_complete() {
    // Inside its turn, and left open by an earlier park that closed only the turn.
    for in_turn in [true, false] {
        let mut agent = agent();
        let mut first = FirstMessageRecord::new("origin", "do the task", AT).unwrap();
        first.fence_dispatch(1, 1, AT.into()).unwrap();
        first.mark_execution_observed(AT.into()).unwrap();
        agent.conversation.first_message = Some(first);
        if in_turn {
            agent.status = AgentStatus::Working;
            agent.conversation.active_turn = Some(1);
        }

        let parked = prepare_parked_agent(&agent, AT).unwrap();

        let first = parked.agent.conversation.first_message.as_ref().unwrap();
        assert_eq!(
            first.state,
            FirstMessageDelivery::Failed,
            "a parked Agent must not keep a first message that blocks later messages"
        );
        let failed = AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        };
        let expected = if in_turn {
            let interrupted = AgentLogKind::TurnInterrupted { turn_sequence: 1 };
            vec![interrupted, failed, parked_from(AgentStatus::Working)]
        } else {
            vec![failed, parked_from(AgentStatus::Ready)]
        };
        assert_eq!(parked.logs, expected);
        assert_eq!(parked.agent.conversation.active_turn, None);
    }
}

#[test]
fn parking_keeps_a_first_message_that_was_never_attempted() {
    let mut agent = agent();
    let queued = FirstMessageRecord::new("origin", "do the task", AT).unwrap();
    agent.conversation.first_message = Some(queued.clone());

    let parked = prepare_parked_agent(&agent, AT).unwrap();

    assert_eq!(parked.agent.conversation.first_message, Some(queued));
    assert_eq!(parked.logs, vec![parked_from(AgentStatus::Ready)]);
}
