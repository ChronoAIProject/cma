use vstd::string::StringSliceAdditionalSpecFns;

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

pub open spec fn preparation_action_rule(stage: AgentPreparationStage, action: &str) -> bool {
    match stage {
        AgentPreparationStage::WaitForWorkspace => action@ == "waiting for the Workspace"@,
        AgentPreparationStage::AddWorktree => action@ == "adding the Worktree"@,
        AgentPreparationStage::MaterializeHome => action@ == "preparing the Agent home"@,
        AgentPreparationStage::InstallSkill => action@ == "installing an Agent skill"@,
        AgentPreparationStage::OpenConversation => action@ == "opening the Agent conversation"@,
        AgentPreparationStage::PublishReady => action@ == "publishing Agent readiness"@,
    }
}

pub open spec fn initial_preparation_rule<H>(
    log: &AgentLogKind<H>, result: Option<(AgentPreparationStage, &TypedFailure)>,
) -> bool {
    result == match log {
        AgentLogKind::InitialPreparationFailed { stage, failure } => Some((*stage, failure)),
        AgentLogKind::Historical { preparation_failure: Some((stage, failure)), .. } => Some((*stage, failure)),
        _ => None::<(AgentPreparationStage, &TypedFailure)>,
    }
}

pub open spec fn retained_startup_step(event: Option<&str>, step: Option<&str>) -> bool {
    event is Some && event->0@ == "work_step_failed"@
        && step is Some && (step->0@ == "publish_connection"@ || step->0@ == "dispatch_first_message"@)
}

pub open spec fn capacity_failure_rule<H>(
    log: &AgentLogKind<H>, event: Option<&str>, step: Option<&str>, source: CapacityFailure<'_>,
) -> bool {
    match log {
        AgentLogKind::LifecycleCapacityExhausted { failure } => source == CapacityFailure::Recorded(failure),
        AgentLogKind::InitialPreparationFailed { failure, .. } => source == CapacityFailure::Recorded(failure),
        AgentLogKind::Historical { preparation_failure, .. } => if retained_startup_step(event, step) {
            source is RetainedStep
        } else {
            match preparation_failure {
                Some((_, failure)) => source == CapacityFailure::Recorded(failure),
                None => source is Absent,
            }
        },
        _ => source is Absent,
    }
}

pub open spec fn command_origin_rule<H>(entry: &AgentLogEntry<AgentLogKind<H>>, origin: Option<&str>) -> bool {
    match entry.kind {
        AgentLogKind::TurnStarted { turn_sequence, origin_key: Some(key), .. } => if turn_sequence == entry.seq
            && "command:".spec_bytes().is_prefix_of(vstd::utf8::encode_utf8(key@)) {
            origin is Some && origin->0@ == key@
        } else {
            origin is None
        },
        _ => origin is None,
    }
}

} // verus!
