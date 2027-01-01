//! Local observation and cancellation of live Agent owners.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_spec.rs");

// Rule — Borrow the captured Agent and instance while preserving the epoch and protocol exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures borrow_owner_stamp_rule(agent, instance, epoch, protocol, result)))]
pub fn borrow_owner_stamp<'a>(
    agent: &'a String,
    instance: &'a String,
    epoch: u64,
    protocol: u32,
) -> OwnerStamp<'a> {
    (agent.as_str(), instance.as_str(), epoch, protocol)
}

/// The four fields of an ownership token in wire order.
pub type OwnerStamp<'a> = (&'a str, &'a str, u64, u32);

// Rule — A retained owner is identical only when all four token fields match, including protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_owner_rule(expected, observed, result)))]
pub fn exact_owner(expected: OwnerStamp, observed: Option<OwnerStamp>) -> bool {
    let Some(owner) = observed else {
        return false;
    };
    owner.0 == expected.0 && owner.1 == expected.1 && owner.2 == expected.2 && owner.3 == expected.3
}

// Rule — The captured authority must name this agent and this manager instance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_owner_rule(agent, instance, captured, result)))]
pub fn local_owner(agent: &str, instance: &str, captured: OwnerStamp) -> bool {
    captured.0 == agent && captured.1 == instance
}

// Rule — A retained recording needs the exact captured token and live authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recording_owner_rule(expected, captured, current, result)))]
pub fn recording_owner(expected: OwnerStamp, captured: Option<OwnerStamp>, current: bool) -> bool {
    exact_owner(expected, captured) && current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentOwner {
    Local,
    Owned,
    Refuse,
}

// Rule — A coordinator requires a matching current authority and must be ready before attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_owner_plan_rule(agent, instance, captured, current, ready, result)))]
pub fn attachment_owner_plan(
    agent: &str,
    instance: Option<&str>,
    captured: Option<OwnerStamp>,
    current: bool,
    ready: bool,
) -> AttachmentOwner {
    let Some(instance) = instance else {
        return AttachmentOwner::Local;
    };
    match captured {
        Some(owner) if local_owner(agent, instance, owner) && current && ready => {
            AttachmentOwner::Owned
        }
        _ => AttachmentOwner::Refuse,
    }
}

// Rule — The entry must be published and still running for this exact conversation and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recording_target_rule(conversation, generation, entry, result)))]
pub fn recording_target(
    conversation: &str,
    generation: u64,
    entry: Option<(&str, u64, bool, bool)>,
) -> bool {
    let Some((recorded, attached, published, finished)) = entry else {
        return false;
    };
    published && !finished && recorded == conversation && attached == generation
}

use layer2_core::{
    agent_ownership::{execution_authority, Authority, OwnershipCoordinator, OwnershipToken},
    AgentId,
};
use std::{
    collections::HashMap,
    sync::Arc,
};
use tokio::task::AbortHandle;

// formal: core — Borrow the original fields of the captured ownership token. | ownership::borrow_owner_stamp
pub(crate) fn stamp(token: &OwnershipToken) -> OwnerStamp<'_> {
    borrow_owner_stamp(&token.agent_id.0, &token.instance_id, token.epoch, token.protocol)
}

// formal: core — Compare the original expected token with every field of the retained token. | ownership::exact_owner
pub fn exact_ownership_token(expected: &OwnershipToken, retained: Option<&OwnershipToken>) -> bool {
    exact_owner(stamp(expected), retained.map(stamp))
}

/// Conversation, runtime generation, publication state, task and its captured authority.
pub type RecordingEntry<'a> = (&'a str, u64, bool, &'a AbortHandle, Option<&'a Authority>);

// formal: core — Read the task and then the captured authority only for the selected published registry entry. | ownership::recording_owner
pub fn owned_target_is_recording(
    conversation: &str,
    generation: u64,
    token: &OwnershipToken,
    record: Option<RecordingEntry<'_>>,
) -> bool {
    let Some((id, runtime, published, task, authority)) = record else {
        return false;
    };
    if !recording_target(
        conversation,
        generation,
        Some((id, runtime, published, published && task.is_finished())),
    ) {
        return false;
    }
    authority_is_current(token, authority)
}

// formal: core — Read current status only after matching every field of the expected ownership token. | ownership::recording_owner
pub fn authority_is_current(token: &OwnershipToken, authority: Option<&Authority>) -> bool {
    let expected = stamp(token);
    let captured = authority.map(|owner| stamp(&owner.token));
    let current = exact_owner(expected, captured) && authority.is_some_and(Authority::is_current);
    recording_owner(expected, captured, current)
}

/// With no installed coordinator the registry can run locally. Otherwise use
/// the authority captured when this operation began, before checking readiness.
// formal: core — Read task-local authority and coordinator readiness only for the corresponding manager and Agent. | ownership::attachment_owner_plan
pub fn attachment_owner(
    coordinator: Option<&OwnershipCoordinator>,
    id: &AgentId,
) -> Result<Option<Arc<Authority>>, StaleOwner> {
    let instance = coordinator.map(|owner| owner.instance_id.as_str());
    let authority = instance.and_then(|_| execution_authority());
    let captured = authority.as_ref().map(|owner| stamp(&owner.token));
    let current = match (instance, captured, authority.as_deref()) {
        (Some(instance), Some(captured), Some(owner)) if local_owner(&id.0, instance, captured) => {
            owner.is_current()
        }
        _ => false,
    };
    let ready = current && coordinator.is_some_and(OwnershipCoordinator::is_ready);
    match attachment_owner_plan(&id.0, instance, captured, current, ready) {
        AttachmentOwner::Local => Ok(None),
        AttachmentOwner::Owned => Ok(authority),
        AttachmentOwner::Refuse => Err(StaleOwner),
    }
}

#[derive(Debug)]
pub struct StaleOwner;

/// Cancel only matching local tasks. A successor's durable connection is left alone.
// formal: core — Read both maps under the caller's registry lock and cancel only an exact token match. | ownership::exact_owner
pub fn detach_owner<T>(
    entries: &mut HashMap<AgentId, T>,
    staged: &mut HashMap<AgentId, T>,
    token: &OwnershipToken,
    owner: fn(&T) -> Option<&Authority>,
    abort: fn(T),
) {
    for rows in [entries, staged] {
        let captured = rows.get(&token.agent_id).and_then(owner);
        if exact_owner(
            stamp(token),
            captured.map(|authority| stamp(&authority.token)),
        ) {
            if let Some(entry) = rows.remove(&token.agent_id) {
                abort(entry);
            }
        }
    }
}
