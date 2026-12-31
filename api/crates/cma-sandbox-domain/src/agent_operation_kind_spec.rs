verus! {

pub open spec fn operation_intent_kind_rule(intent: &AgentOperationIntent, kind: AgentOperationKind) -> bool {
    match intent {
        AgentOperationIntent::RefreshContext { .. } => kind is RefreshContext,
        AgentOperationIntent::UpdateSettings { .. } => kind is UpdateSettings,
        AgentOperationIntent::SendMessage { .. } => kind is SendMessage,
        AgentOperationIntent::Steer { .. } => kind is Steer,
        AgentOperationIntent::Interrupt => kind is Interrupt,
        AgentOperationIntent::AnswerApproval { .. } => kind is AnswerApproval,
    }
}

} // verus!
