//! Decide whether one stored reconnect hint still holds its exact Agent and runtime.

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Agent fields that allow a hint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldAgent<'a> {
    pub reattachable: bool,
    pub deleted: bool,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The Sandbox fields that allow a hint. Each flag names lifecycle work that is present.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldSandbox<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub runtime: bool,
    pub operation: bool,
    pub checkpoint_capture: bool,
    pub runtime_update: bool,
    pub runtime_provision: bool,
    pub suspended_runtime: bool,
    pub home_recovery: bool,
    pub unpublished_recovery: bool,
    pub archive_pending: bool,
}

/// The numbers of one hint key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldNumbers {
    pub generation: i64,
    pub attempts: i64,
    pub command_generation: i64,
    pub provision_generation: Option<i64>,
    pub high_water: i64,
}

/// Everything that identifies the held Agent, its parents and its runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldKey<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub conversation: &'a str,
    pub ready_at: &'a str,
    pub runtime_id: &'a str,
    pub runtime_version: &'a str,
    pub bound_at: &'a str,
    pub boot_id: Option<&'a str>,
    pub numbers: HoldNumbers,
}

/// The versions, protocol, fences and times of one stored hint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HoldHint {
    pub version: i64,
    pub classifier: i64,
    pub owner_protocol: i64,
    pub receiver_lease_ms: i64,
    pub owner_epoch: i64,
    pub claimed_revision: i64,
    pub observed_at_ms: i64,
    pub until_ms: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldTime {
    Future,
    Held,
    Expired,
}

// Rule — Only a reattachable, retained Agent in its own quiet Active Sandbox can be held.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_eligible_rule(agent, sandbox, result)))]
pub fn hold_eligible(agent: &HoldAgent<'_>, sandbox: &HoldSandbox<'_>) -> bool {
    agent.reattachable
        && !agent.deleted
        && agent.sandbox == sandbox.id
        && agent.owner == sandbox.owner
        && matches!(sandbox.status, SandboxStatus::Active)
        && sandbox.runtime
        && !sandbox.operation
        && !sandbox.checkpoint_capture
        && !sandbox.runtime_update
        && !sandbox.runtime_provision
        && !sandbox.suspended_runtime
        && !sandbox.home_recovery
        && !sandbox.unpublished_recovery
        && !sandbox.archive_pending
}

// Rule — Every key text has 1 to 512 bytes and every key number is in its stored range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_key_valid_rule(text_bytes, boot_bytes, numbers, result)))]
pub fn hold_key_valid(
    text_bytes: &[usize],
    boot_bytes: Option<usize>,
    numbers: &HoldNumbers,
) -> bool {
    let boot = match boot_bytes {
        Some(bytes) => 1 <= bytes && bytes <= 512,
        None => true,
    };
    let provision = match numbers.provision_generation {
        Some(generation) => generation > 0,
        None => true,
    };
    if !boot
        || !provision
        || numbers.generation <= 0
        || numbers.command_generation < 0
        || numbers.high_water < 0
        || numbers.attempts < 0
        || numbers.attempts > u32::MAX as i64
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= text_bytes.len(),
            forall |i: int| 0 <= i < index ==> 1 <= #[trigger] text_bytes@[i] <= 512,
        decreases text_bytes.len() - index
    ))]
    while index < text_bytes.len() {
        if text_bytes[index] == 0 || text_bytes[index] > 512 {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The hint applies only to the exact Agent, parents, conversation, work and runtime it named.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_key_matches_rule(current, stored, result)))]
pub fn hold_key_matches(current: &HoldKey<'_>, stored: &HoldKey<'_>) -> bool {
    current.owner == stored.owner
        && current.sandbox == stored.sandbox
        && current.workspace == stored.workspace
        && current.worktree == stored.worktree
        && current.conversation == stored.conversation
        && current.ready_at == stored.ready_at
        && current.runtime_id == stored.runtime_id
        && current.runtime_version == stored.runtime_version
        && current.bound_at == stored.bound_at
        && current.boot_id == stored.boot_id
        && current.numbers.generation == stored.numbers.generation
        && current.numbers.attempts == stored.numbers.attempts
        && current.numbers.command_generation == stored.numbers.command_generation
        && current.numbers.provision_generation == stored.numbers.provision_generation
        && current.numbers.high_water == stored.numbers.high_water
}

// Rule — A stored hint has exactly eleven fields, fifteen key fields and at most 4096 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_shape_rule(fields, key_fields, bytes, result)))]
pub fn hold_shape(fields: usize, key_fields: usize, bytes: usize) -> bool {
    fields == 11 && key_fields == 15 && bytes <= 4096
}

// Rule — Accept only version one under the current protocol and lease, with a fence and one exact minute.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_hint_valid_rule(hint, owner_protocol, receiver_lease_ms, result)))]
pub fn hold_hint_valid(hint: &HoldHint, owner_protocol: i64, receiver_lease_ms: i64) -> bool {
    hint.version == 1
        && hint.classifier == 1
        && hint.owner_protocol == owner_protocol
        && hint.receiver_lease_ms == receiver_lease_ms
        && hint.owner_epoch > 0
        && hint.claimed_revision > 0
        && hint.until_ms.checked_sub(hint.observed_at_ms) == Some(60_000)
}

// Rule — An observation is named by 64 lowercase hexadecimal digits or by a canonical UUID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_observation_rule(text, canonical, result)))]
pub fn observation_named(text: &[u8], canonical: bool) -> bool {
    crate::rules::lower_hex_64(text) || canonical
}

// Rule — A hint is accepted only with valid values, a named observation and a bounded key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_hint_accepted_rule(hint, owner_protocol, receiver_lease_ms, observation, key, result)))]
pub fn hint_accepted(
    hint: &HoldHint,
    owner_protocol: i64,
    receiver_lease_ms: i64,
    observation: bool,
    key: bool,
) -> bool {
    hold_hint_valid(hint, owner_protocol, receiver_lease_ms) && observation && key
}

// Rule — A hint holds from its observation until just before its end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_time_rule(observed_at_ms, until_ms, now_ms, result)))]
pub fn hold_time(observed_at_ms: i64, until_ms: i64, now_ms: i64) -> HoldTime {
    if now_ms >= until_ms {
        HoldTime::Expired
    } else if observed_at_ms <= now_ms {
        HoldTime::Held
    } else {
        HoldTime::Future
    }
}
