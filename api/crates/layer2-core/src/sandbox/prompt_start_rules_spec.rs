verus! {

pub open spec fn confirmation_rule(
    owner: Option<ConfirmingOwner>,
    agent: &str,
    same_attachment: bool,
    allowed: bool,
) -> bool {
    allowed == (same_attachment && (owner is Some ==> owner->0.live && owner->0.agent@ == agent@))
}

pub open spec fn unbegun_prompt_rule(claimed: bool, result: UnbegunPrompt) -> bool {
    (result is StaysQueued) == claimed
}

} // verus!
