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
    match requested_operation {
        Some(requested) if requested != recorded_operation => {
            return ReplayQualification::StaleFence;
        }
        _ => {}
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextualReplay {
    NoParent,
    ObserveParent,
    Forbidden,
}

// Rule — Only contextual replay checks a supplied actor; the actor must name the authenticated ordinary caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_contextual_replay_rule(contextual, actor, caller, result)))]
pub fn lifecycle_contextual_replay(
    contextual: bool,
    actor: Option<Option<&str>>,
    caller: &str,
) -> ContextualReplay {
    if !contextual {
        return ContextualReplay::NoParent;
    }
    match actor {
        None => ContextualReplay::ObserveParent,
        Some(Some(subject)) if subject == caller => ContextualReplay::ObserveParent,
        _ => ContextualReplay::Forbidden,
    }
}

// Rule — A lost lifecycle claim belongs to the current assigned shard, or rank zero for an unsharded claim, and its old holder must be absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_takeover_eligible_rule(shard, assigned, rank_zero, holder, live, result)))]
pub fn lifecycle_takeover_eligible(
    shard: Option<u16>,
    assigned: &[u16],
    rank_zero: bool,
    holder: &str,
    live: &[String],
) -> bool {
    if let Some(bucket) = shard {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            0 <= index <= assigned.len(),
            forall|i: int| 0 <= i < index ==> assigned@[i] != bucket,
            decreases assigned.len() - index,
        ))]
        while index < assigned.len() && assigned[index] != bucket {
            index += 1;
        }
        if index == assigned.len() {
            return false;
        }
    } else if !rank_zero {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= live.len(),
        forall|i: int| 0 <= i < index ==> live@[i]@ != holder@,
        decreases live.len() - index,
    ))]
    while index < live.len() {
        if live[index].as_str() == holder {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Unallocated creation cancellation is observable only as failed with neither Sandbox nor Agent identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_cancellation_settled_rule(status, sandbox, agent, result)))]
pub fn lifecycle_cancellation_settled(status: &str, sandbox: Option<&str>, agent: Option<&str>) -> bool {
    status == "failed" && sandbox.is_none() && agent.is_none()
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextualParent<'a> {
    NoParent,
    Forbidden,
    Workspace(&'a str),
    Sandbox(&'a str),
}

// Rule — A contextual replay may observe only the original caller's selected parent. The Workspace takes precedence over an explicit Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_contextual_parent_rule(workspace, sandbox, actor, caller, result)))]
pub fn lifecycle_contextual_parent<'a>(
    workspace: Option<&'a str>,
    sandbox: Option<&'a str>,
    actor: Option<Option<&str>>,
    caller: &str,
) -> ContextualParent<'a> {
    match lifecycle_contextual_replay(workspace.is_some() || sandbox.is_some(), actor, caller) {
        ContextualReplay::NoParent => ContextualParent::NoParent,
        ContextualReplay::Forbidden => ContextualParent::Forbidden,
        ContextualReplay::ObserveParent => match (workspace, sandbox) {
            (Some(id), _) => ContextualParent::Workspace(id),
            (None, Some(id)) => ContextualParent::Sandbox(id),
            (None, None) => ContextualParent::NoParent,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplaySandboxRead<E> {
    Accessible,
    Missing,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplaySandboxRefusal<E> {
    Forbidden,
    Service(E),
}

// Rule — A missing replay Sandbox is forbidden. Other failures retain the exact service error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_replay_sandbox_access_rule(read, result)))]
pub fn lifecycle_replay_sandbox_access<E>(
    read: ReplaySandboxRead<E>,
) -> Result<(), ReplaySandboxRefusal<E>> {
    match read {
        ReplaySandboxRead::Accessible => Ok(()),
        ReplaySandboxRead::Missing => Err(ReplaySandboxRefusal::Forbidden),
        ReplaySandboxRead::Failed(error) => Err(ReplaySandboxRefusal::Service(error)),
    }
}
