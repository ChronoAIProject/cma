use crate::ownership::{OwnerStamp, exact_owner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("relay_assembly_rules_spec.rs");

// Rule — The addressed instance must be live at this sample and available for new relay requests.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures relay_member_admission_rule(addressed, instance, now_ms, expires_at_ms, draining, admitted)))]
pub fn relay_member_admission(
    addressed: &str,
    instance: &str,
    now_ms: i64,
    expires_at_ms: i64,
    draining: bool,
) -> bool {
    addressed == instance && expires_at_ms > now_ms && !draining
}

// Rule — Select the first compatible, undrained live entry for the exact addressed instance.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures relay_first_live_member_rule(addressed, now_ms, members@, selected)))]
pub fn relay_first_live_member(
    addressed: &str,
    now_ms: i64,
    members: &[(&str, i64, bool)],
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= members.len(),
            forall |i: int| 0 <= i < index ==>
                !relay_live_member_entry(addressed, now_ms, #[trigger] members@[i]),
        decreases members.len() - index,
    ))]
    while index < members.len() {
        let member = members[index];
        if relay_member_admission(addressed, member.0, now_ms, member.1, member.2) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — An owner route expires at the earlier of its lease and the member's lease.
#[cfg_attr(verus_keep_ghost, verus_spec(expiry => ensures relay_owner_expiry_rule(owner, member, expiry)))]
pub fn relay_owner_expiry(owner: i64, member: i64) -> i64 {
    if owner < member { owner } else { member }
}

// Rule — The existing signed clock difference represents a route lifetime only when positive.
#[cfg_attr(verus_keep_ghost, verus_spec(lifetime => ensures relay_owner_lifetime_rule(remaining_ms, lifetime)))]
pub fn relay_owner_lifetime(remaining_ms: i64) -> Option<u64> {
    if remaining_ms > 0 {
        Some(remaining_ms as u64)
    } else {
        None
    }
}

// Rule — Advance the original Store sample by elapsed time, clipped at the signed clock limit.
#[cfg_attr(verus_keep_ghost, verus_spec(projected => ensures relay_sample_clock_rule(sample_ms, elapsed_ms, projected)))]
pub fn relay_sample_clock(sample_ms: i64, elapsed_ms: u128) -> i64 {
    let elapsed = if elapsed_ms <= i64::MAX as u128 {
        elapsed_ms as i64
    } else {
        i64::MAX
    };
    if sample_ms > i64::MAX - elapsed {
        i64::MAX
    } else {
        sample_ms + elapsed
    }
}

// Rule — At local owner acquisition, hash only a supplied peer request and only when diagnostics are enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(hash => ensures relay_owner_diagnostic_rule(peer, enabled, hash)))]
pub fn relay_owner_diagnostic<Request: Copy>(peer: Option<Request>, enabled: bool) -> Option<Request> {
    if enabled { peer } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedAuthority {
    Stale,
    WrongToken,
    Use,
}

// Rule — Currency wins as the refusal. A current authority must have the complete observed token.
#[cfg_attr(verus_keep_ghost, verus_spec(resolved => ensures relay_resolved_authority_rule(current, authority, owner, resolved)))]
pub fn relay_resolved_authority(
    current: bool,
    authority: OwnerStamp<'_>,
    owner: OwnerStamp<'_>,
) -> ResolvedAuthority {
    if !current {
        ResolvedAuthority::Stale
    } else if exact_owner(authority, Some(owner)) {
        ResolvedAuthority::Use
    } else {
        ResolvedAuthority::WrongToken
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerRead<Sample> {
    Refuse,
    UseMembership(Sample),
    ReadMembership,
}

// Rule — Closed readiness refuses, otherwise use the verified sample when one was carried.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures relay_owner_read_rule(ready, sampled, next)))]
pub fn relay_owner_read<Sample>(ready: bool, sampled: Option<Sample>) -> OwnerRead<Sample> {
    if !ready {
        OwnerRead::Refuse
    } else {
        match sampled {
            Some(sample) => OwnerRead::UseMembership(sample),
            None => OwnerRead::ReadMembership,
        }
    }
}
