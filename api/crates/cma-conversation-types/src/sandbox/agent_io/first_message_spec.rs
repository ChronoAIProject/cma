verus! {

pub open spec fn first_message_rule(
    actor: &ResourceActor, source: AgentSourceKind, result: bool,
) -> bool {
    match source {
        AgentSourceKind::Trigger | AgentSourceKind::Onboarding => result,
        AgentSourceKind::UserInterface | AgentSourceKind::Api | AgentSourceKind::Channel =>
            result == (actor is Trigger),
    }
}

}
