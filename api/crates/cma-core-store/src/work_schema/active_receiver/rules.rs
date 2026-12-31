//! Decide which member may reserve the Active receiver of a Sandbox, and read stored epochs and shards.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Sandbox-owned effect an Active receiver grant authorizes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveReceiverPurpose {
    /// Credential delivery; reservable only while a delivery is due.
    CredentialDelivery,
    /// A Workspace mutation on the Active runtime.
    Workspace,
}

/// A receiver epoch as the row stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredEpoch {
    /// The field is missing or null.
    Absent,
    Integer(i64),
    /// Any other BSON type.
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservedEpoch {
    Known(u64),
    Negative,
    Malformed,
}

/// The started runtime of one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReceiverRuntime<'a> {
    pub runtime: &'a str,
    pub generation: Option<u64>,
    pub boot: Option<&'a str>,
}

/// The member that asks for a grant and the Sandbox it asks for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReceiverEvidence<'a> {
    pub status: SandboxStatus,
    pub protocol: u32,
    pub current_protocol: u32,
    pub member: &'a str,
    pub shard_is_owned: bool,
    pub runtime: Option<ReceiverRuntime<'a>>,
}

// Rule — A stored shard counts only when it equals the shard of the row's own identity.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures row_shard_rule(stored, expected, current)))]
pub fn row_shard_is_current(stored: Option<i64>, expected: u16) -> bool {
    match stored {
        Some(stored) => stored == expected as i64,
        None => false,
    }
}

// Rule — A missing receiver epoch is 0. A negative epoch and one of another type are refused separately.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures stored_epoch_rule(stored, epoch)))]
pub fn observed_epoch(stored: StoredEpoch) -> ObservedEpoch {
    match stored {
        StoredEpoch::Absent => ObservedEpoch::Known(0),
        StoredEpoch::Integer(value) if value >= 0 => ObservedEpoch::Known(value as u64),
        StoredEpoch::Integer(_) => ObservedEpoch::Negative,
        StoredEpoch::Malformed => ObservedEpoch::Malformed,
    }
}

// Rule — A grant needs an Active Sandbox, the current protocol, a named member that owns the shard, and a started runtime with a generation and a boot identity.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures receiver_generation_rule(evidence, generation)))]
pub fn receiver_generation(evidence: ReceiverEvidence<'_>) -> Option<u64> {
    let ReceiverRuntime {
        runtime,
        generation: Some(generation),
        boot: Some(boot),
    } = evidence.runtime?
    else {
        return None;
    };
    if matches!(evidence.status, SandboxStatus::Active)
        && evidence.protocol == evidence.current_protocol
        && !evidence.member.is_empty()
        && evidence.shard_is_owned
        && generation > 0
        && !runtime.is_empty()
        && !boot.is_empty()
    {
        Some(generation)
    } else {
        None
    }
}

// Rule — A Sandbox under a numbered operation writes with that operation's fence, any other one with the unnumbered fence.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures receiver_fence_rule(operation, unnumbered, fence)))]
pub fn receiver_fence(operation: Option<u64>, unnumbered: u64) -> u64 {
    match operation {
        Some(fence) => fence,
        None => unnumbered,
    }
}

// Rule — Only a credential delivery is bound to the exact revision and to a due delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures due_delivery_rule(purpose, bound)))]
pub fn requires_due_delivery(purpose: ActiveReceiverPurpose) -> bool {
    matches!(purpose, ActiveReceiverPurpose::CredentialDelivery)
}

// Rule — A live grant is used as it is while more than half of its term is left.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures grant_is_fresh_rule(expires_at_ms, server_now_ms, term_ms, fresh)))]
pub fn grant_is_fresh(expires_at_ms: i64, server_now_ms: i64, term_ms: i64) -> bool {
    expires_at_ms as i128 - server_now_ms as i128 > (term_ms / 2) as i128
}

// Rule — A new reservation takes the epoch directly after the observed one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_epoch_rule(observed, next)))]
pub fn next_receiver_epoch(observed: u64) -> Option<u64> {
    observed.checked_add(1)
}
