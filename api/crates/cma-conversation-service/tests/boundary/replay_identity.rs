use cma_conversation_service::replay_identity::*;
use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::{SubjectId, resource_access::ResourceOwner};

#[test]
fn window_uses_both_authority_coordinates() {
    let held = || ReplayWindowIdentity { agent: "agent", created_at: "retained" };
    assert!(replay_window_identity(held(), held()));
    assert!(!replay_window_identity(
        held(),
        ReplayWindowIdentity { agent: "other", created_at: "retained" },
    ));
    assert!(!replay_window_identity(
        held(),
        ReplayWindowIdentity { agent: "agent", created_at: "later" },
    ));
}

#[test]
fn only_a_candidate_turn_start_can_read_the_command() {
    assert_eq!(replay_entry_action(None, Some(15)), ReplayEntryAction::Keep);
    assert_eq!(replay_entry_action(Some("cmd"), None), ReplayEntryAction::Corrupt);
    assert_eq!(replay_entry_action(Some("cmd"), Some(15)), ReplayEntryAction::ReadCommand(15));
}

#[test]
fn exact_message_and_claim_precede_the_timestamp_reads() {
    let person = ResourceOwner::Person { subject: SubjectId::new("same-subject") };
    let organization = ResourceOwner::Organization { subject: SubjectId::new("same-subject") };
    let expected = ExpectedReplayCommand {
        command: "command", agent: "agent", owner: &person, turn: 7, sequence: 7,
        appended_at: "event-time",
    };
    let observed = ObservedReplayCommand {
        command: "command", agent: "agent", owner: &person, operation: AgentOperationKind::SendMessage,
        dispatch_turn: 7, claim_command: "command", claim_agent: "agent", fenced_at: "event-time",
    };
    assert!(replay_command_identity(&expected, &observed));
    assert!(!replay_command_identity(&expected, &ObservedReplayCommand {
        owner: &organization, ..observed
    }));
    assert!(!replay_command_identity(&expected, &ObservedReplayCommand {
        claim_command: "different", ..observed
    }));
    assert!(!replay_command_identity(&expected, &ObservedReplayCommand {
        operation: AgentOperationKind::Steer, ..observed
    }));
}

#[test]
fn creation_boundary_keeps_equality_and_rejects_the_predecessor() {
    assert!(replay_time(9, 9));
    assert!(replay_time(10, 9));
    assert!(!replay_time(8, 9));
}

#[test]
fn a_later_invalid_row_still_refuses_after_the_original_prefix() {
    let rows = [
        ReplayEntryInput { candidate: None, started: Some(3) },
        ReplayEntryInput { candidate: Some("first"), started: Some(7) },
        ReplayEntryInput { candidate: Some("invalid"), started: None },
        ReplayEntryInput { candidate: Some("later"), started: Some(10) },
    ];
    assert_eq!(
        replay_page_actions(&rows),
        [ReplayEntryAction::Keep, ReplayEntryAction::ReadCommand(7), ReplayEntryAction::Corrupt]
    );
}
