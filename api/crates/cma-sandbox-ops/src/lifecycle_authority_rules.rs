//! Admission, replay, custody and finality rules for Agent lifecycle operations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayQualification {
    Allowed,
    StaleFence,
    MissingWire,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalState {
    Limit,
    Conflict,
    Ready,
    Incomplete,
}

// Rule — Creation needs own-Sandbox use; only a request without any retained parent also needs Sandbox creation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_creation_granted_rule(own, create, workspace, sandbox, result)))]
pub fn lifecycle_creation_granted(own: bool, create: bool, workspace: bool, sandbox: bool) -> bool {
    own && (workspace || sandbox || create)
}

// Rule — Covered submission keys require either a recorded replay operation or an admission fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_submission_fenced_rule(covered, replay, fence, result)))]
pub fn lifecycle_submission_fenced(covered: bool, replay: bool, fence: bool) -> bool {
    !covered || replay || fence
}

// Rule — A mismatched explicitly requested operation is stale before the original deployment and wire-digest evidence is checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_replay_qualification_rule(requested_operation, recorded_operation, recorded_wire, requested_deployment, requested_digest, result)))]
pub fn lifecycle_replay_qualification(
    requested_operation: Option<&str>,
    recorded_operation: &str,
    recorded_wire: Option<(&str, &str)>,
    requested_deployment: &str,
    requested_digest: &str,
) -> ReplayQualification {
    if let Some(requested) = requested_operation {
        if requested != recorded_operation {
            return ReplayQualification::StaleFence;
        }
    }
    match recorded_wire {
        Some((deployment, digest))
            if deployment == requested_deployment && digest == requested_digest =>
        {
            ReplayQualification::Allowed
        }
        _ => ReplayQualification::MissingWire,
    }
}

// Rule — An absent recorded parent is compatible; an existing parent must match the authenticated observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_retained_parent_rule(recorded, observed, result)))]
pub fn lifecycle_retained_parent(recorded: Option<&str>, observed: &str) -> bool {
    match recorded {
        Some(parent) => parent == observed,
        None => true,
    }
}

// Rule — A lost lifecycle claim belongs to the current assigned shard, or rank zero for an unsharded claim, and its old holder must be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_takeover_eligible_rule(assigned_bucket, rank_zero, holder_live, result)))]
pub fn lifecycle_takeover_eligible(
    assigned_bucket: Option<bool>,
    rank_zero: bool,
    holder_live: bool,
) -> bool {
    assigned_bucket.unwrap_or(rank_zero) && !holder_live
}

// Rule — Unallocated creation cancellation is observable only as failed with neither Sandbox nor Agent identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_cancellation_settled_rule(failed, sandbox, agent, result)))]
pub fn lifecycle_cancellation_settled(failed: bool, sandbox: bool, agent: bool) -> bool {
    failed && !sandbox && !agent
}

// Rule — A limit failure takes precedence over an ordinary error and success; an outcome absent both failure and Agent is incomplete.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_terminal_state_rule(limit, error, agent, result)))]
pub fn lifecycle_terminal_state(limit: bool, error: bool, agent: bool) -> TerminalState {
    if limit {
        TerminalState::Limit
    } else if error {
        TerminalState::Conflict
    } else if agent {
        TerminalState::Ready
    } else {
        TerminalState::Incomplete
    }
}

// Rule — A selected GitHub connection or operation requires managed setup in a new Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_setup_allowed_rule(selected, managed, parent, result)))]
pub fn lifecycle_repository_setup_allowed(selected: bool, managed: bool, parent: bool) -> bool {
    !selected || (managed && !parent)
}

// Rule — Only the ordinary managed Agent lane can omit the explicit runtime image pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_pin_image_rule(canary, explicit, desktop, machine, result)))]
pub fn lifecycle_pin_image(canary: bool, explicit: bool, desktop: bool, machine: bool) -> bool {
    canary || explicit || desktop || machine
}

// Rule — Repository task or operation needs a GitHub service scope outside public-repository mode, once only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_add_github_scope_rule(public_repository, repository_work, present, result)))]
pub fn lifecycle_add_github_scope(
    public_repository: bool,
    repository_work: bool,
    present: bool,
) -> bool {
    !public_repository && repository_work && !present
}
