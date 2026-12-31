verus! {

pub open spec fn recovery_policy_fence_rule(captured: PolicyFence, original: PolicyFence, allowed: bool) -> bool {
    allowed == ((captured.sandbox@, captured.created_at@, captured.revision)
        == (original.sandbox@, original.created_at@, original.revision))
}

pub open spec fn recovery_share_limit_rule(count: usize, limit: usize, allowed: bool) -> bool {
    allowed == (count as int <= limit as int)
}

}
