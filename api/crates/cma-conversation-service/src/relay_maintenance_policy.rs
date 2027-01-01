//! Owner and transport qualification for the maintenance relay.

use crate::ownership::{exact_owner, OwnerStamp};
use crate::relay_diagnostics::Refusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_maintenance_policy_spec.rs");

// Rule — An observed lease is live strictly before its expiry at the membership sample.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures maintenance_lease_live_rule(expires_ms, sample_ms, live)))]
pub fn maintenance_lease_live(expires_ms: i64, sample_ms: i64) -> bool {
    expires_ms > sample_ms
}

// Rule — Only the original missing-owner result permits the newly observed owner path.
#[cfg_attr(verus_keep_ghost, verus_spec(resume => ensures maintenance_resume_owner_rule(previous, resume)))]
pub fn maintenance_resume_owner(previous: Refusal) -> bool {
    matches!(previous, Refusal::OwnerMissing)
}

// Rule — Epoch zero is the claim invitation. Every nonzero epoch names an existing owner lease.
#[cfg_attr(verus_keep_ghost, verus_spec(invitation => ensures maintenance_claim_invitation_rule(epoch, invitation)))]
pub fn maintenance_claim_invitation(epoch: u64) -> bool {
    epoch == 0
}

// RFC 9110, sections 15.3.5 and 15.6.4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NO_CONTENT: u16 = 204;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SERVICE_UNAVAILABLE: u16 = 503;

// Rule — Either acknowledgment or unavailable can precede the authoritative owner reread.
#[cfg_attr(verus_keep_ghost, verus_spec(reread => ensures maintenance_invitation_reply_rule(status, reread)))]
pub fn maintenance_invitation_reply(status: u16) -> bool {
    matches!(status, NO_CONTENT | SERVICE_UNAVAILABLE)
}

// Rule — A retained runtime binding must name the exact control handle.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures maintenance_runtime_matches_rule(retained, handle, accepted)))]
pub fn maintenance_runtime_matches(retained: Option<&str>, handle: &str) -> bool {
    matches!(retained, Some(runtime) if runtime == handle)
}

// Rule — Every reply names the requested Agent and selected member. An existing lease also requires exact token identity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures maintenance_reply_owner_rule(agent, member, sent, received, valid)))]
pub fn maintenance_reply_owner(
    agent: &str,
    member: &str,
    sent: OwnerStamp<'_>,
    received: OwnerStamp<'_>,
) -> bool {
    received.0 == agent
        && received.1 == member
        && (maintenance_claim_invitation(sent.2) || exact_owner(sent, Some(received)))
}

// Rule — A draining member has made progress when it is gone or owns strictly fewer Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures maintenance_member_progress_rule(before, observed, progress)))]
pub fn maintenance_member_progress(before: u32, observed: Option<u32>) -> bool {
    match observed {
        None => true,
        Some(current) => current < before,
    }
}

// Rule — The original draining member changes the exact timeout refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures maintenance_wait_refusal_rule(draining, refusal)))]
pub fn maintenance_wait_refusal(draining: bool) -> Refusal {
    if draining {
        Refusal::OwnerMemberUnavailable
    } else {
        Refusal::OwnerMissing
    }
}

// Rule — Each response chunk fits the original saturating remaining byte allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures maintenance_reply_capacity_rule(limit, buffered, chunk, fits)))]
pub fn maintenance_reply_capacity(limit: usize, buffered: usize, chunk: usize) -> bool {
    chunk <= limit.saturating_sub(buffered)
}

// Rule — A serialized request can use the peer transport only within the installed limit.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures maintenance_request_capacity_rule(limit, encoded, fits)))]
pub fn maintenance_request_capacity(limit: usize, encoded: usize) -> bool {
    encoded <= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsOwnerResolution<T> {
    Destination(T),
    Missing,
    Refuse(Refusal),
}

// Rule — Retain an observed destination. Only the missing-owner refusal requests another lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(resolution => ensures maintenance_settings_resolution_rule(&observed, &resolution)))]
pub fn maintenance_settings_resolution<T>(
    observed: Result<T, Refusal>,
) -> SettingsOwnerResolution<T> {
    match observed {
        Ok(found) => SettingsOwnerResolution::Destination(found),
        Err(Refusal::OwnerMissing) => SettingsOwnerResolution::Missing,
        Err(refusal) => SettingsOwnerResolution::Refuse(refusal),
    }
}

// Rule — A missing Agent is still prepared only when the durable store has no owner history.
#[cfg_attr(verus_keep_ghost, verus_spec(prepared => ensures maintenance_missing_agent_rule(owned_before, prepared)))]
pub fn maintenance_missing_agent(owned_before: bool) -> bool {
    !owned_before
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MaintenanceExchange<T, E> {
    Reply(T),
    Refusal(E, Refusal),
    Deadline,
}

// Rule — Keep the actual reply or the stage's original error. A timeout has its own result.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures maintenance_exchange_rule(&observed, &outcome)))]
pub fn maintenance_exchange<T, E, Timeout>(
    observed: Result<Result<T, (E, Refusal)>, Timeout>,
) -> MaintenanceExchange<T, E> {
    match observed {
        Ok(Ok(reply)) => MaintenanceExchange::Reply(reply),
        Ok(Err((error, refusal))) => MaintenanceExchange::Refusal(error, refusal),
        Err(_) => MaintenanceExchange::Deadline,
    }
}

// Rule — Wait for a selected draining member only while its observed membership is still live.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures maintenance_draining_member_rule(draining, expires_ms, sample_ms, wait)))]
pub fn maintenance_draining_member(draining: bool, expires_ms: i64, sample_ms: i64) -> bool {
    draining && maintenance_lease_live(expires_ms, sample_ms)
}

// Rule — Only the original missing-owner refusal reaches the readiness read.
#[cfg_attr(verus_keep_ghost, verus_spec(resume =>
    requires maintenance_ready_one_answer(previous, ready),
    ensures maintenance_resume_current_owner_rule(previous, ready, resume)
))]
pub fn maintenance_resume_current_owner(previous: Refusal, ready: impl FnOnce() -> bool) -> bool {
    maintenance_resume_owner(previous) && ready()
}

// Rule — Only a current membership sample can satisfy the existing drain wait.
#[cfg_attr(verus_keep_ghost, verus_spec(progress =>
    requires maintenance_sample_one_answer(current, draining, observe_member),
    ensures maintenance_sample_progress_rule(current, draining, observe_member, progress)
))]
pub fn maintenance_sample_progress(
    current: bool,
    draining: Option<u32>,
    observe_member: impl FnOnce() -> Option<u32>,
) -> bool {
    if !current {
        return false;
    }
    match draining {
        None => true,
        Some(before) => maintenance_member_progress(before, observe_member()),
    }
}


// Rule — Retain the first exact member identity in the sample's stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_member_index_rule(addressed, members@, result)))]
pub fn maintenance_member_index(addressed: &str, members: &[(&str, i64, bool)]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= members.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] members@[i]).0@ != addressed@,
        decreases members.len() - index,
    ))]
    while index < members.len() {
        if members[index].0 == addressed {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Wait only for a live, draining first identity match. Later duplicate identities cannot replace it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_draining_owner_rule(addressed, at, members@, result)))]
pub fn maintenance_draining_owner(
    addressed: &str,
    at: i64,
    members: &[(&str, i64, bool)],
) -> Option<usize> {
    let Some(index) = maintenance_member_index(addressed, members) else {
        return None;
    };
    let (_, expiry, draining) = members[index];
    if maintenance_draining_member(draining, expiry, at) {
        Some(index)
    } else {
        None
    }
}
