//! Decide which parents take a new Agent and what its launch must have recorded.
use crate::workspace_admission::rules::AdmissionKind;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The parent that does not take the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentRefusal {
    Workspace,
    Sandbox,
}

/// A stored Sandbox with the state of the Workspace in it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentState<'a> {
    pub owner: &'a str,
    pub workspace: WorkspaceStatus,
    /// The Agent belongs to the first start of this Sandbox.
    pub bootstrap: bool,
    /// The Sandbox takes new children in its present state.
    pub accepts: bool,
}

/// The launch and the request name different initiations, or none.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OtherInitiation;

/// Only a stored Workspace of the same owner takes the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures child_workspace_owner_rule(stored, owner, owned)))]
pub fn workspace_is_owned(stored: Option<&str>, owner: &str) -> bool {
    match stored {
        Some(stored) => stored == owner,
        None => false,
    }
}

/// A Sandbox of another owner counts as a missing Workspace. The first start needs no ready parents.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures child_parent_refusal_rule(sandbox, owner, refusal)))]
pub fn parent_refusal(sandbox: Option<ParentState<'_>>, owner: &str) -> Option<ParentRefusal> {
    let Some(sandbox) = sandbox else {
        return Some(ParentRefusal::Sandbox);
    };
    if sandbox.owner != owner {
        return Some(ParentRefusal::Workspace);
    }
    if sandbox.bootstrap {
        return None;
    }
    match sandbox.workspace {
        WorkspaceStatus::Ready if sandbox.accepts => None,
        WorkspaceStatus::Ready => Some(ParentRefusal::Sandbox),
        _ => Some(ParentRefusal::Workspace),
    }
}

/// An Agent of the Workspace Profile never revives its Sandbox. It needs a running one.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures child_profile_parent_rule(kind, status, ready)))]
pub fn profile_parent_ready(kind: AdmissionKind, status: SandboxStatus) -> bool {
    match (kind, status) {
        (AdmissionKind::Profile, SandboxStatus::Active) => true,
        (AdmissionKind::Profile, _) => false,
        _ => true,
    }
}

/// Only a Trigger is a cause of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(cause => ensures child_cause_rule(kind, by_trigger, by_agent, cause)))]
pub fn creation_cause<C>(kind: AdmissionKind, by_trigger: C, by_agent: C) -> C {
    match kind {
        AdmissionKind::Trigger => by_trigger,
        AdmissionKind::Manual | AdmissionKind::Profile | AdmissionKind::Lifecycle => by_agent,
    }
}

/// A launch with a recorded input needs the initiation of the request. Every other launch has none to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        (own is Some && given is Some) ==> crate::rules::single_answer(equal, (own->Some_0, given->Some_0)),
    ensures child_initiation_rule(recorded, own, given, equal, result),
))]
pub fn recorded_initiation<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    recorded: bool,
    own: Option<&'a T>,
    given: Option<&'a T>,
    equal: F,
) -> Result<Option<&'a T>, OtherInitiation> {
    if !recorded {
        return Ok(None);
    }
    match (own, given) {
        (Some(own), Some(given)) => {
            if equal(own, given) {
                Ok(Some(own))
            } else {
                Err(OtherInitiation)
            }
        }
        _ => Err(OtherInitiation),
    }
}
