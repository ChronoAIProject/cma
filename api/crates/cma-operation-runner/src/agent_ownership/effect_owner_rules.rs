//! Decide which captured owner covers an effect, which member permit it needs and which work a member may take.

use super::OwnershipLease;
use crate::writer::numbered_expiry_first;
use cma_sandbox_domain::ownership::Member;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("effect_owner_rules_spec.rs");

/// What the authority of the running task says about one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityState {
    Uncaptured,
    Revoked,
    Current,
}

/// Whether this process may take a discovered Agent, or why it leaves it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveredWork {
    Take,
    ForeignOwner,
    ActiveClaim,
    AssignedElsewhere,
}

/// Rule — A captured owner covers an effect only if it owns exactly that Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(covers => ensures owner_covers_result(owned, agent, covers)))]
pub fn owner_covers(owned: Option<&str>, agent: &str) -> bool {
    match owned {
        Some(owned) => owned == agent,
        None => false,
    }
}

/// Rule — The authority of another Agent says nothing about this one. An own authority counts only while it is not revoked.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures authority_state_result(owned, agent, current, state)))]
pub fn authority_state(owned: Option<&str>, agent: &str, current: bool) -> AuthorityState {
    match owned {
        Some(owned) if owned == agent => {
            if current {
                AuthorityState::Current
            } else {
                AuthorityState::Revoked
            }
        }
        _ => AuthorityState::Uncaptured,
    }
}

/// Rule — An effect opens its session under a member permit only if admission is enabled, the owner's member has a name and that member is not this process's own.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures effect_permit_result(member, admitted, needed)))]
pub fn effect_needs_permit(member: &str, admitted: Option<&str>) -> bool {
    match admitted {
        Some(own) => !member.is_empty() && own != member,
        None => false,
    }
}

/// Rule — A captured owner is fenced only after its member's permit is held, unless admission is off or the member has no name.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures missing_permit_result(member, admitted, held, missing)))]
pub fn permit_is_missing(member: &str, admitted: Option<&str>, held: bool) -> bool {
    match admitted {
        Some(_) => !member.is_empty() && !held,
        None => false,
    }
}

/// Rule — A stored work claim belongs to the current owner only if it carries exactly the owner's epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures work_epoch_result(stored, epoch, same)))]
pub fn claim_has_epoch(stored: Option<i64>, epoch: u64) -> bool {
    match stored {
        Some(stored) => stored >= 0 && stored as u64 == epoch,
        None => false,
    }
}

/// Rule — A recorded owner is live only strictly before its expiry at the time of the membership.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures live_owner_result(expires_at_ms, now_ms, live)))]
pub fn recorded_owner_is_live(expires_at_ms: Option<i64>, now_ms: i64) -> bool {
    match expires_at_ms {
        Some(expires_at_ms) => expires_at_ms > now_ms,
        None => false,
    }
}

/// Rule — Use the exact stored lease for the live-owner path only while its expiry is strictly after the membership sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_live_owner_result(owner, now_ms, result)))]
pub fn discovery_live_owner(owner: Option<&OwnershipLease>, now_ms: i64) -> Option<&OwnershipLease> {
    match owner {
        Some(lease) if recorded_owner_is_live(Some(lease.expires_at_ms), now_ms) => Some(lease),
        _ => None,
    }
}

/// Rule — Carry the exact candidate into the due page only for the Take disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovered_candidate_result(work, candidate, result)))]
pub fn discovered_candidate<Candidate>(work: DiscoveredWork, candidate: Candidate) -> Option<Candidate> {
    match work {
        DiscoveredWork::Take => Some(candidate),
        _ => None,
    }
}

/// Rule — Work of a live owner belongs to that owner. This process leaves its own work alone only while a claim of the same epoch ends strictly after now.
#[cfg_attr(verus_keep_ghost, verus_spec(work => ensures owned_work_result(owner, instance, stored_epoch, epoch, claimed_until, now, work)))]
pub fn owned_work(
    owner: &str,
    instance: &str,
    stored_epoch: Option<i64>,
    epoch: u64,
    claimed_until: Option<&str>,
    now: &str,
) -> DiscoveredWork {
    if owner != instance {
        return DiscoveredWork::ForeignOwner;
    }
    let claim_runs = match claimed_until {
        Some(until) => numbered_expiry_first(until.as_bytes(), now.as_bytes()),
        None => false,
    };
    let same_epoch = match stored_epoch {
        Some(stored) => stored >= 0 && stored as u64 == epoch,
        None => false,
    };
    if same_epoch && claim_runs {
        DiscoveredWork::ActiveClaim
    } else {
        DiscoveredWork::Take
    }
}

/// Rule — Work without a live owner goes to the member that placement prefers, if it can claim a slot. A full member may still take back an Agent that it owned last, because that needs no new slot.
#[cfg_attr(verus_keep_ghost, verus_spec(work => ensures unowned_work_result(preferred, instance, now_ms, prior, work)))]
pub fn unowned_work(
    preferred: Option<&Member>,
    instance: &str,
    now_ms: i64,
    prior: Option<&str>,
) -> DiscoveredWork {
    let member = match preferred {
        Some(member) => member,
        None => return DiscoveredWork::AssignedElsewhere,
    };
    let owned_last = match prior {
        Some(prior) => prior == instance,
        None => false,
    };
    let is_full = member.owned_agents == member.max_owned_agents;
    if member.instance_id.as_str() != instance {
        DiscoveredWork::AssignedElsewhere
    } else if member.can_claim(now_ms) || (owned_last && is_full) {
        DiscoveredWork::Take
    } else {
        DiscoveredWork::AssignedElsewhere
    }
}

/// Rule — An effect needs the permit of its owner only if the task owns exactly that Agent and the owner belongs to another named member.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures owned_effect_permit_result(owned, agent, member, admitted, holds)))]
pub fn owned_effect_needs_permit(
    owned: Option<&str>,
    agent: &str,
    member: &str,
    admitted: Option<&str>,
) -> bool {
    owner_covers(owned, agent) && effect_needs_permit(member, admitted)
}
