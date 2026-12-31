verus! {

pub open spec fn tool_open_initial_rule(
    incarnation: Option<u64>, status: AgentStatus, operation: Option<MajorOpKind>, valid: bool,
) -> bool {
    valid == (incarnation == Some(1u64) && !(status is Restarting)
        && !(operation matches Some(kind) && kind is RestartAgent))
}

pub open spec fn tool_open_conversation_rule(
    requested: Option<&str>, observed: Option<&str>, valid: bool,
) -> bool {
    valid == match (requested, observed) {
        (None, _) => true,
        (Some(requested), Some(observed)) => requested@ == observed@,
        _ => false,
    }
}

pub open spec fn tool_open_generation_rule(agent: Option<u64>, sandbox: Option<u64>, valid: bool) -> bool {
    valid == (agent matches Some(value) && sandbox == Some(value))
}

}
