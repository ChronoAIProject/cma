//! Compare the retained Channel policy fence before an append, retry or read.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("policy_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChannelPolicyFence<'a> {
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub revision: Option<u64>,
}

// Rule — Admit one Sandbox incarnation at the same policy revision on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_policy_fence_rule(left, right, result)))]
pub fn same_channel_policy_fence(left: ChannelPolicyFence<'_>, right: ChannelPolicyFence<'_>) -> bool {
    left.sandbox == right.sandbox
        && left.created_at == right.created_at
        && left.revision.unwrap_or(0) == right.revision.unwrap_or(0)
}
