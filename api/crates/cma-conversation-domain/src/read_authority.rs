//! Which view of an Agent a reader gets, and when a held view is still the same one.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_authority_spec.rs");

/// The view of a response that a reader gets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseAudience {
    Personal,
    Binding,
    Shared,
}

/// The records of a held read, each compared with the current one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldTarget {
    pub agent: bool,
    pub conversation: bool,
    pub worktree: bool,
    pub workspace: bool,
    pub sandbox: bool,
}

// Rule — A read is personal when the reader owns the resource. The policy names the owner, and the Sandbox does so without a policy. A read through a binding is never personal.
#[cfg_attr(verus_keep_ghost, verus_spec(personal =>
    ensures personal_read_rule(through_binding, policy_owner, sandbox_owner, personal),
))]
pub fn read_is_personal(
    through_binding: bool,
    policy_owner: Option<bool>,
    sandbox_owner: bool,
) -> bool {
    if through_binding {
        return false;
    }
    match policy_owner {
        Some(owner) => owner,
        None => sandbox_owner,
    }
}

// Rule — The owner gets the personal view, a binding gets its own view, and everybody else gets the shared view.
#[cfg_attr(verus_keep_ghost, verus_spec(audience =>
    ensures response_audience_rule(owner, through_binding, audience),
))]
pub fn response_audience(owner: bool, through_binding: bool) -> ResponseAudience {
    if owner {
        ResponseAudience::Personal
    } else if through_binding {
        ResponseAudience::Binding
    } else {
        ResponseAudience::Shared
    }
}

// Rule — A held stream read serves a request for the same Agent by the same caller, unless it already observes a shared read.
#[cfg_attr(verus_keep_ghost, verus_spec(serves =>
    ensures held_stream_rule(same_agent, same_caller, observing, serves),
))]
pub fn held_stream_serves(same_agent: bool, same_caller: bool, observing: Option<u64>) -> bool {
    same_agent && same_caller && observing.is_none()
}

// Rule — A held history read may be released while its Agent, conversation, worktree, Workspace and Sandbox are all the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures held_target_rule(target, same),
))]
pub fn held_target_is_current(target: HeldTarget) -> bool {
    target.agent && target.conversation && target.worktree && target.workspace && target.sandbox
}
