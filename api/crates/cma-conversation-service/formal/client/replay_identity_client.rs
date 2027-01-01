use cma_conversation_service::replay_identity::*;
use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::resource_access::ResourceOwner;
use vstd::prelude::*;

verus! {

pub fn window_uses_both_authority_coordinates() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
        reveal_strlit("retained");
        reveal_strlit("later");
    }
    let exact = replay_window_identity(
        ReplayWindowIdentity { agent: "agent", created_at: "retained" },
        ReplayWindowIdentity { agent: "agent", created_at: "retained" },
    );
    let other_agent = replay_window_identity(
        ReplayWindowIdentity { agent: "agent", created_at: "retained" },
        ReplayWindowIdentity { agent: "other", created_at: "retained" },
    );
    let other_creation = replay_window_identity(
        ReplayWindowIdentity { agent: "agent", created_at: "retained" },
        ReplayWindowIdentity { agent: "agent", created_at: "later" },
    );
    assert(exact && !other_agent && !other_creation); // checks replay_window_identity_rule with window_uses_both_authority_coordinates in replay_identity::window_uses_both_authority_coordinates
}

pub fn only_a_candidate_turn_start_can_read_the_command() {
    let no_candidate = replay_entry_action(None, Some(15));
    let bad_event = replay_entry_action(Some("cmd"), None);
    let read = replay_entry_action(Some("cmd"), Some(15));
    assert(no_candidate == ReplayEntryAction::Keep && bad_event == ReplayEntryAction::Corrupt && read == ReplayEntryAction::ReadCommand(15)); // checks replay_entry_action_rule with only_a_candidate_turn_start_can_read_the_command in replay_identity::only_a_candidate_turn_start_can_read_the_command
}

pub fn exact_message_and_claim_precede_the_timestamp_reads(owner: &ResourceOwner) {
    proof {
        reveal_strlit("agent");
        reveal_strlit("command");
        reveal_strlit("different");
        reveal_strlit("event-time");
    }
    let expected = ExpectedReplayCommand {
        command: "command", agent: "agent", owner, turn: 7, sequence: 7, appended_at: "event-time",
    };
    let exact = replay_command_identity(&expected, &ObservedReplayCommand {
        command: "command", agent: "agent", owner, operation: AgentOperationKind::SendMessage,
        dispatch_turn: 7, claim_command: "command", claim_agent: "agent", fenced_at: "event-time",
    });
    let wrong_claim = replay_command_identity(&expected, &ObservedReplayCommand {
        command: "command", agent: "agent", owner, operation: AgentOperationKind::SendMessage,
        dispatch_turn: 7, claim_command: "different", claim_agent: "agent", fenced_at: "event-time",
    });
    let wrong_operation = replay_command_identity(&expected, &ObservedReplayCommand {
        command: "command", agent: "agent", owner, operation: AgentOperationKind::Steer,
        dispatch_turn: 7, claim_command: "command", claim_agent: "agent", fenced_at: "event-time",
    });
    assert(exact && !wrong_claim && !wrong_operation); // checks replay_command_identity_rule with exact_message_and_claim_precede_the_timestamp_reads in replay_identity::exact_message_and_claim_precede_the_timestamp_reads
}

pub fn creation_boundary_keeps_equality_and_rejects_the_predecessor() {
    let equal = replay_time(9, 9);
    let after = replay_time(10, 9);
    let before = replay_time(8, 9);
    assert(equal && after && !before); // checks replay_time_rule with creation_boundary_keeps_equality_and_rejects_the_predecessor in replay_identity::creation_boundary_keeps_equality_and_rejects_the_predecessor
}

pub fn a_later_invalid_row_still_refuses_after_the_original_prefix() {
    let rows = [
        ReplayEntryInput { candidate: None, started: Some(3) },
        ReplayEntryInput { candidate: Some("first"), started: Some(7) },
        ReplayEntryInput { candidate: Some("invalid"), started: None },
        ReplayEntryInput { candidate: Some("later"), started: Some(10) },
    ];
    let actions = replay_page_actions(&rows);
    assert(actions@.len() == 3 && actions@[0] == ReplayEntryAction::Keep && actions@[1] == ReplayEntryAction::ReadCommand(7) && actions@[2] == ReplayEntryAction::Corrupt); // checks replay_page_actions_rule with a_later_invalid_row_still_refuses_after_the_original_prefix in replay_identity::a_later_invalid_row_still_refuses_after_the_original_prefix
}

}
