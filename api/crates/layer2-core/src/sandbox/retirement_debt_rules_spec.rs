verus! {

pub open spec fn ends_with_the_retirement(effect: AgentEffect) -> bool {
    effect is AddWorktree || effect is MaterializeHome || effect is OpenConversation
}

pub open spec fn retirement_effect_rule(effect: AgentEffect, local: bool) -> bool {
    local == ends_with_the_retirement(effect)
}

pub open spec fn retirement_effects_rule(effects: &[AgentEffect], local: bool) -> bool {
    local <==> forall |i: int| 0 <= i < effects@.len() ==> ends_with_the_retirement(#[trigger] effects@[i])
}

} // verus!
