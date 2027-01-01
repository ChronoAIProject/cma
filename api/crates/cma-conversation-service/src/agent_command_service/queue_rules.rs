//! How long a command waits, and who may change one that still waits.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("queue_rules_spec.rs");

use super::admission_rules::{
    same_authority, same_owner, same_policy, Authority, Owner, Policy, Work,
};
use super::reading_rules::{same_actor, Actor};

// Rule — Only a message opens a response.
#[cfg_attr(verus_keep_ghost, verus_spec(opens => ensures opens_response_rule(work, opens)))]
pub fn opens_response(work: Work) -> bool {
    matches!(work, Work::Message)
}

// Rule — A message through a binding waits as long as the binding says. Every other command waits the ordinary time.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures queue_seconds_rule(work, binding, ordinary, seconds)))]
pub fn queue_seconds(work: Work, binding: Option<u32>, ordinary: u64) -> u64 {
    match (work, binding) {
        (Work::Message, Some(binding)) => binding as u64,
        _ => ordinary,
    }
}

// Rule — A reservation expects the revision of its caller, or else the observed one.
#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures reserved_revision_rule(asked, observed, revision)))]
pub fn reserved_revision(asked: Option<u64>, observed: u64) -> u64 {
    match asked {
        Some(asked) => asked,
        None => observed,
    }
}

// Rule — The permission is checked again after a custody that was not confirmed, and always before paid work.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures fences_custody_rule(paid, confirmed, again)))]
pub fn fences_custody(paid: bool, confirmed: bool) -> bool {
    paid || !confirmed
}

// Rule — A command that needs money is refused when no receipt of it exists.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures unpaid_refusal_rule(needs_money, admitted, refused)))]
pub fn unpaid_refusal(needs_money: bool, admitted: bool) -> bool {
    needs_money && !admitted
}

// Rule — The last attempt of an edit is not followed by another observation.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures last_edit_rule(attempt, attempts, last)))]
pub fn last_edit(attempt: usize, attempts: usize) -> bool {
    attempt >= attempts
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EditScope<'a> {
    pub agent_created_at: &'a str,
    pub workspace: &'a str,
    pub workspace_created_at: Option<&'a str>,
    pub worktree: &'a str,
    pub runtime_generation: Option<u64>,
    pub actor: Actor<'a>,
    pub owner: Owner<'a>,
    pub authority: Authority<'a>,
    pub policy: Policy<'a>,
}

// Rule — An edit is repeated only for the same Agent, Workspace, worktree and runtime, by the same actor for the same owner under the same authority and policy.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_edit_scope_rule(first, fresh, same)))]
pub fn same_edit_scope(first: EditScope<'_>, fresh: EditScope<'_>) -> bool {
    let same_workspace = match (first.workspace_created_at, fresh.workspace_created_at) {
        (Some(first), Some(fresh)) => first == fresh,
        (None, None) => true,
        _ => false,
    };
    let same_generation = match (first.runtime_generation, fresh.runtime_generation) {
        (Some(first), Some(fresh)) => first == fresh,
        (None, None) => true,
        _ => false,
    };
    first.agent_created_at == fresh.agent_created_at
        && first.workspace == fresh.workspace
        && first.worktree == fresh.worktree
        && same_workspace
        && same_generation
        && same_actor(first.actor, fresh.actor)
        && same_owner(first.owner, fresh.owner)
        && same_authority(first.authority, fresh.authority)
        && same_policy(first.policy, fresh.policy)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct FirstMessage<'a> {
    pub waits: bool,
    pub command: &'a str,
    pub response: Option<&'a str>,
}

// Rule — A cancellation reaches the first message of an Agent only while that message waits and has the named command and response.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures cancels_first_message_rule(message, command, response, first)))]
pub fn cancels_first_message(
    message: Option<FirstMessage<'_>>,
    command: &str,
    response: &str,
) -> bool {
    match message {
        Some(message) => {
            let same_response = match message.response {
                Some(named) => named == response,
                None => false,
            };
            message.waits && message.command == command && same_response
        }
        None => false,
    }
}

// Rule — The first message of an Agent is cancelled only by the owner of that Agent. Every other waiting message is cancelled at once.
#[cfg_attr(verus_keep_ghost, verus_spec(at_once => ensures cancels_at_once_rule(first_message, owned_agent, agent, at_once)))]
pub fn cancels_at_once(first_message: bool, owned_agent: Option<&str>, agent: &str) -> bool {
    match owned_agent {
        Some(owned) => !first_message || owned == agent,
        None => !first_message,
    }
}

// Rule — A continuation is refused once its source has ended. The times are in nanoseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures source_ended_rule(source_end, now, ended)))]
pub fn source_ended(source_end: u128, now: u128) -> bool {
    source_end <= now
}

// Rule — A continuation waits until its source ends, and at most one day. The times are in seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures continuation_end_rule(source_end, admitted, end)))]
pub fn continuation_end(source_end: u64, admitted: u64) -> u64 {
    if admitted > u64::MAX - 86_400 || source_end <= admitted + 86_400 {
        source_end
    } else {
        admitted + 86_400
    }
}
