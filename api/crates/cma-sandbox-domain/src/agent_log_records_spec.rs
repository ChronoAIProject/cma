verus! {

pub open spec fn conversation_log_event_rule<H>(log: &AgentLogKind<H>, event: ConversationLogEvent<'_>) -> bool {
    match log {
        AgentLogKind::Created { .. } => event is Created,
        AgentLogKind::ConversationOpened { .. } => event is ConversationOpened,
        AgentLogKind::RuntimeGenerationRetired { .. } => event is RuntimeGenerationRetired,
        AgentLogKind::ConversationGap { .. } => event is ConversationGap,
        AgentLogKind::TurnStarted { turn_sequence, .. } => event == ConversationLogEvent::Start(*turn_sequence),
        AgentLogKind::OwnerMessage { content } => match event {
            ConversationLogEvent::Owner(text) => text@ == content@,
            _ => false,
        },
        AgentLogKind::AgentMessage { content } => match event {
            ConversationLogEvent::Assistant(text) => text@ == content@,
            _ => false,
        },
        AgentLogKind::TurnCompleted { turn_sequence } => event == ConversationLogEvent::Complete(*turn_sequence),
        AgentLogKind::TurnFailed { turn_sequence, .. } => event == ConversationLogEvent::Failed(*turn_sequence),
        AgentLogKind::TurnInterrupted { turn_sequence } => event == ConversationLogEvent::Interrupted(*turn_sequence),
        _ => event is Other,
    }
}


pub open spec fn log_row_source_rule<K>(entry: &AgentLogEntry<K>, source: AgentLogRowSource<'_>) -> bool {
    source.agent_id.0@ == entry.agent_id.0@
        && source.sequence == entry.seq
        && source.appended_at@ == entry.appended_at@
}

pub open spec fn terminal_turn_rule<H>(log: &AgentLogKind<H>, result: Option<AgentLogTerminalTurn>) -> bool {
    match log {
        AgentLogKind::TurnCompleted { turn_sequence } => result is Some
            && result->0.kind is Completed && result->0.sequence == *turn_sequence,
        AgentLogKind::TurnInterrupted { turn_sequence } => result is Some
            && result->0.kind is Interrupted && result->0.sequence == *turn_sequence,
        AgentLogKind::TurnFailed { turn_sequence, .. } => result is Some
            && result->0.kind is Failed && result->0.sequence == *turn_sequence,
        _ => result is None,
    }
}


pub open spec fn answer_turn_boundary_rule<H>(log: &AgentLogKind<H>, boundary: bool) -> bool {
    boundary == (log is Created || log is ConversationOpened || log is RuntimeGenerationRetired
        || log is ConversationGap || log is TurnStarted || log is TurnCompleted || log is TurnFailed
        || log is TurnInterrupted)
}

}
