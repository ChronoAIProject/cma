use layer2_core::sandbox::retirement_debt_rules::*;
use layer2_core::sandbox::AgentEffect;

verus! {

pub fn check_retirement_effect() {
    let worktree = effect_is_retirement_local(AgentEffect::AddWorktree);
    let home = effect_is_retirement_local(AgentEffect::MaterializeHome);
    let conversation = effect_is_retirement_local(AgentEffect::OpenConversation);
    let close = effect_is_retirement_local(AgentEffect::CloseProcess);
    let home_removal = effect_is_retirement_local(AgentEffect::RemoveHome);
    let worktree_removal = effect_is_retirement_local(AgentEffect::RemoveWorktree);
    assert(worktree && home && conversation && !close && !home_removal && !worktree_removal); // checks retirement_effect_rule with check_retirement_effect in retirement_debt::a_retirement_ends_only_the_effects_of_its_own_home_and_runtime
}

pub fn check_retirement_effects(local: AgentEffect, outside: AgentEffect)
    requires
        local is AddWorktree || local is MaterializeHome || local is OpenConversation,
        outside is CloseProcess || outside is RemoveHome || outside is RemoveWorktree,
{
    let none: &[AgentEffect] = &[];
    let one: &[AgentEffect] = &[local];
    let all: &[AgentEffect] = &[AgentEffect::AddWorktree, AgentEffect::MaterializeHome, AgentEffect::OpenConversation];
    let first: &[AgentEffect] = &[outside, local];
    let last: &[AgentEffect] = &[local, outside];
    let middle: &[AgentEffect] = &[local, outside, local];
    let (empty, single, several) = (every_effect_is_retirement_local(none), every_effect_is_retirement_local(one), every_effect_is_retirement_local(all));
    let (leading, closing, between) = (every_effect_is_retirement_local(first), every_effect_is_retirement_local(last), every_effect_is_retirement_local(middle));
    assert(!ends_with_the_retirement(first@[0]) && !ends_with_the_retirement(last@[1]) && !ends_with_the_retirement(middle@[1]));
    assert(empty && single && several && !leading && !closing && !between); // checks retirement_effects_rule with check_retirement_effects in retirement_debt::one_outside_effect_holds_a_retirement_at_every_place
}

} // verus!
