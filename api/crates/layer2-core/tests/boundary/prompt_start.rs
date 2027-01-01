use layer2_core::sandbox::prompt_start_rules::{
    may_confirm, unbegun_prompt, ConfirmingOwner, UnbegunPrompt,
};

#[test]
fn only_the_live_owner_of_this_agent_confirms_on_the_same_attachment() {
    let owner = |agent, live| Some(ConfirmingOwner { agent, live });
    for (owner, allowed) in [
        (None, true),
        (owner("agent-a", true), true),
        (owner("agent-a", false), false),
        (owner("agent-b", true), false),
        (owner("agent-b", false), false),
    ] {
        assert_eq!(may_confirm(owner, "agent-a", true), allowed);
        assert!(!may_confirm(owner, "agent-a", false));
    }
}

#[test]
fn only_a_claimed_message_waits_for_another_attempt() {
    assert_eq!(unbegun_prompt(true), UnbegunPrompt::StaysQueued);
    assert_eq!(unbegun_prompt(false), UnbegunPrompt::Refused);
}
