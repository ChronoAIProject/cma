//! Decide receiver authority from the recorded and offered owner identities.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observed_owner_spec.rs");

use crate::decisions::{admit_owner, advance_announcement, revoke_owner, supersedes_session, Revocation};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OwnerIdentity<'a> {
    Agent { agent: &'a str },
    Sandbox { sandbox: &'a str, generation: u64, home: &'a str, boot: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedOwner<'a> {
    pub protocol: u32,
    pub member: &'a str,
    pub epoch: u64,
    pub identity: OwnerIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures exact_owner_rule(left, right, same)))]
pub fn same_owner(left: ObservedOwner<'_>, right: ObservedOwner<'_>) -> bool {
    left.protocol == right.protocol && left.member == right.member && left.epoch == right.epoch
        && match (left.identity, right.identity) {
            (OwnerIdentity::Agent { agent: left }, OwnerIdentity::Agent { agent: right }) => left == right,
            (
                OwnerIdentity::Sandbox {
                    sandbox: left_sandbox, generation: left_generation, home: left_home, boot: left_boot,
                },
                OwnerIdentity::Sandbox {
                    sandbox: right_sandbox, generation: right_generation, home: right_home, boot: right_boot,
                },
            ) => left_sandbox == right_sandbox && left_generation == right_generation
                && left_home == right_home && left_boot == right_boot,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures observed_owner_admission_rule(current, incoming, retired, allowed)))]
pub fn observed_owner_admissible(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>, retired: bool,
) -> bool {
    match current {
        None => admit_owner(None, incoming.epoch, false, retired),
        Some(current) => admit_owner(Some(current.epoch), incoming.epoch, same_owner(current, incoming), retired),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_owner_revocation_rule(current, incoming, result)))]
pub fn observed_owner_revocation(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>,
) -> Revocation {
    match current {
        None => revoke_owner(None, incoming.epoch, false),
        Some(current) => revoke_owner(Some(current.epoch), incoming.epoch, same_owner(current, incoming)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_owner_supersession_rule(announcement, session, revoked, result)))]
pub fn observed_owner_supersedes(
    announcement: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>, revoked: bool,
) -> bool {
    match (announcement, session) {
        (None, _) => false,
        (Some(announcement), None) => supersedes_session(Some(announcement.epoch), None, false, revoked),
        (Some(announcement), Some(session)) => supersedes_session(
            Some(announcement.epoch), Some(session.epoch), same_owner(announcement, session), revoked,
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_owner_announcement_rule(
    current, incoming, previous_revoked, revoked, result
)))]
pub fn observed_owner_advances(
    current: Option<ObservedOwner<'_>>, incoming: ObservedOwner<'_>, previous_revoked: bool, revoked: bool,
) -> bool {
    match current {
        None => advance_announcement(None, incoming.epoch, false, previous_revoked, revoked),
        Some(current) => advance_announcement(
            Some(current.epoch), incoming.epoch, same_owner(current, incoming), previous_revoked, revoked,
        ),
    }
}

/// A bound session samples the clock only when its recorded owner still holds authority.
#[cfg_attr(verus_keep_ghost, verus_spec(sample => ensures owner_session_clock_rule(current, session, required, retired, sample)))]
pub fn owner_session_needs_clock(
    current: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>, required: bool, retired: bool,
) -> bool {
    match (current, session) {
        (Some(current), Some(session)) => required && !retired && same_owner(current, session),
        _ => false,
    }
}

/// Positive time remaining is required for a bound owner, including at the exact deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures observed_owner_session_rule(
    current, session, required, retired, revision, session_revision, remaining_ns, allowed
)))]
pub fn observed_owner_session_current(
    current: Option<ObservedOwner<'_>>, session: Option<ObservedOwner<'_>>, required: bool, retired: bool,
    revision: u64, session_revision: u64, remaining_ns: Option<u128>,
) -> bool {
    if session.is_none() {
        return !required && revision == session_revision;
    }
    owner_session_needs_clock(current, session, required, retired)
        && matches!(remaining_ns, Some(remaining) if remaining > 0)
}
