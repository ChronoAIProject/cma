verus! {

pub open spec fn agent_process_effect_rule(effect: AgentEffect, result: bool) -> bool {
    result <==> effect is OpenConversation || effect is CloseProcess
}

pub open spec fn agent_open_effect_rule(effect: AgentEffect, result: bool) -> bool {
    result <==> effect is OpenConversation
}

pub open spec fn agent_retirement_local_effect_rule(effect: AgentEffect, result: bool) -> bool {
    result <==> effect is AddWorktree || effect is MaterializeHome || effect is OpenConversation
}

}
