use cma_sandbox_domain::agent_log_records::{AgentLogEntry, AgentLogKind, ConversationLogEvent};
use vstd::prelude::*;

verus! {

pub fn check_title_log_projection<H>(log: &AgentLogKind<H>, text: String, turn: u64) {
    let projected = log.conversation_log_event();
    let delta: AgentLogKind<H> = AgentLogKind::AgentMessageDelta { offset: 0, content: text.clone() };
    let full: AgentLogKind<H> = AgentLogKind::AgentMessage { content: text.clone() };
    let delta_event = delta.conversation_log_event();
    let full_event = full.conversation_log_event();
    let ghost exact_text = match full_event {
        ConversationLogEvent::Assistant(message) => message@ == text@,
        _ => false,
    };
    assert(delta_event is Other && exact_text); // checks conversation_log_event_rule with title_log_projection_client::check_title_log_projection in title_log_projection::projection_uses_full_messages_and_the_original_turn_sequence
    assert(match log {
        AgentLogKind::OwnerMessage { content } => match projected {
            ConversationLogEvent::Owner(message) => message@ == content@,
            _ => false,
        },
        _ => true,
    });
    assert((log is TurnFailed) == (projected is Failed));
    assert((log is TurnInterrupted) == (projected is Interrupted));
    assert((log is Created) == (projected is Created));
    assert((log is ConversationOpened) == (projected is ConversationOpened));
    assert((log is RuntimeGenerationRetired) == (projected is RuntimeGenerationRetired));
    assert((log is ConversationGap) == (projected is ConversationGap));
    let gap: AgentLogKind<H> = AgentLogKind::ConversationGap { frames: 2 };
    let gap_event = gap.conversation_log_event();
    assert(gap_event is ConversationGap);
    let completed: AgentLogKind<H> = AgentLogKind::TurnCompleted { turn_sequence: turn };
    let completed_event = completed.conversation_log_event();
    assert(completed_event == ConversationLogEvent::Complete(turn));
}


pub fn check_log_row_source<K>(entry: &AgentLogEntry<K>) {
    let source = entry.row_source();
    assert(source.sequence == entry.seq); // checks log_row_source_rule with title_log_projection_client::check_log_row_source in title_log_projection::row_coordinates_and_terminal_events_keep_original_values
    assert(source.appended_at@ == entry.appended_at@ && source.agent_id.0@ == entry.agent_id.0@);
}

pub fn check_log_terminal_turn<H>(log: &AgentLogKind<H>) {
    let terminal = log.terminal_turn();
    assert(terminal is Some ==> log is TurnCompleted || log is TurnInterrupted || log is TurnFailed);
    let interrupted: AgentLogKind<H> = AgentLogKind::TurnInterrupted { turn_sequence: 29 };
    let result = interrupted.terminal_turn();
    assert(result is Some && result->0.kind is Interrupted && result->0.sequence == 29); // checks terminal_turn_rule with title_log_projection_client::check_log_terminal_turn in title_log_projection::row_coordinates_and_terminal_events_keep_original_values
    let ignored: AgentLogKind<H> = AgentLogKind::Deleted;
    let absent = ignored.terminal_turn();
    assert(absent is None);
}


pub fn check_answer_turn_boundary<H>(log: &AgentLogKind<H>) {
    let boundary = log.breaks_answer_turn();
    assert(log is ConversationGap ==> boundary);
    assert(log is OwnerMessage || log is AgentMessage || log is AgentMessageDelta ==> !boundary);
    let completed: AgentLogKind<H> = AgentLogKind::TurnCompleted { turn_sequence: 17 };
    let dropped: AgentLogKind<H> = AgentLogKind::ConversationGap { frames: 1 };
    let final_message: AgentLogKind<H> = AgentLogKind::AgentMessage { content: "message".to_owned() };
    let ends_turn = completed.breaks_answer_turn();
    let loses_continuity = dropped.breaks_answer_turn();
    let belongs_to_turn = !final_message.breaks_answer_turn();
    assert(ends_turn && loses_continuity && belongs_to_turn); // checks answer_turn_boundary_rule with title_log_projection_client::check_answer_turn_boundary in title_log_projection::answer_turn_boundaries_keep_original_classification
}

}
