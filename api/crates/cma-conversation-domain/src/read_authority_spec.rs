verus! {

pub open spec fn personal_read_rule(
    through_binding: bool, policy_owner: Option<bool>, sandbox_owner: bool, personal: bool,
) -> bool {
    personal <==> !through_binding && (policy_owner == Some(true) || (policy_owner is None && sandbox_owner))
}

pub open spec fn response_audience_rule(owner: bool, through_binding: bool, audience: ResponseAudience) -> bool {
    match audience {
        ResponseAudience::Personal => owner,
        ResponseAudience::Binding => through_binding && !owner,
        ResponseAudience::Shared => !owner && !through_binding,
    }
}

pub open spec fn held_stream_rule(same_agent: bool, same_caller: bool, observing: Option<u64>, serves: bool) -> bool {
    serves <==> observing is None && same_caller && same_agent
}

pub open spec fn held_target_rule(target: HeldTarget, same: bool) -> bool {
    !same <==> !target.agent || !target.conversation || !target.worktree || !target.workspace || !target.sandbox
}

}
