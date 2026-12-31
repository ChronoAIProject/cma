use layer2_core::sandbox::prompt_start_rules::*;

verus! {

pub fn check_may_confirm() {
    proof {
        reveal_strlit("agent-a");
        reveal_strlit("agent-b");
    }
    let live = ConfirmingOwner { agent: "agent-a", live: true };
    let ended = ConfirmingOwner { agent: "agent-a", live: false };
    assert("agent-a"@[6] != "agent-b"@[6]);
    let foreign = may_confirm(Some(live), "agent-b", true);
    assert(!foreign); // checks confirmation_rule with check_may_confirm in prompt_start::only_the_live_owner_of_this_agent_confirms_on_the_same_attachment
    let expired = may_confirm(Some(ended), "agent-a", true);
    assert(!expired);
    let replaced = may_confirm(Some(live), "agent-a", false);
    assert(!replaced);
    let current = may_confirm(Some(live), "agent-a", true);
    assert(current);
    let unowned = may_confirm(None, "agent-a", true);
    assert(unowned);
}

pub fn check_unbegun_prompt() {
    let claimed = unbegun_prompt(true);
    assert(claimed is StaysQueued); // checks unbegun_prompt_rule with check_unbegun_prompt in prompt_start::only_a_claimed_message_waits_for_another_attempt
    let direct = unbegun_prompt(false);
    assert(direct is Refused);
}

} // verus!
