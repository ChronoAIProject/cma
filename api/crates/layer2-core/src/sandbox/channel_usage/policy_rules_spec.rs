verus! {

pub open spec fn channel_policy_revision(revision: Option<u64>) -> u64 {
    match revision {
        Some(value) => value,
        None => 0,
    }
}

pub open spec fn channel_policy_fence_rule(
    left: ChannelPolicyFence<'_>, right: ChannelPolicyFence<'_>, result: bool,
) -> bool {
    let sandbox = (left.sandbox@, left.created_at@);
    let other = (right.sandbox@, right.created_at@);
    let revision = channel_policy_revision(left.revision);
    let other_revision = channel_policy_revision(right.revision);
    result == (sandbox == other && revision == other_revision)
}

}
