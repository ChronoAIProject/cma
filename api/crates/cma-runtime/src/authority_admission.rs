//! Authority admission, durable ordering and retirement over exact record fields.
use crate::indexed_authority::{Disposition, Resource};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_admission_spec.rs");

/// An authority record is never larger than 64 KiB, including exact equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_format_rule(length, result)))]
pub fn authority_format(length: u64) -> bool {
    length <= 65536
}

/// The retained record must be version one and carry the exact sandbox and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_stamp_rule(stored, sandbox, generation, result)))]
pub fn authority_stamp(stored: (u32,&str,Option<u64>), sandbox: &str, generation: Option<u64>) -> bool {
    stored.0 == 1 && stored.1 == sandbox && stored.2 == generation
}

/// Zero never authorizes an authority record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_epoch_rule(fence, result)))]
pub fn authority_epoch(fence: u64) -> bool {
    fence != 0
}

/// The stored disposition must describe the same operation polarity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_kind_rule(stored, actual, result)))]
pub fn authority_kind(stored: Disposition, actual: Disposition) -> bool {
    matches!((stored,actual),(Disposition::Present,Disposition::Present) | (Disposition::Absent,Disposition::Absent))
}

/// Sort by fence and prefer an absent row over a present row at equal fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_order_rule(fence, disposition, result)))]
pub fn authority_order(fence: u64, disposition: Disposition) -> (u64,bool) {
    (fence, matches!(disposition, Disposition::Absent))
}

/// A retained retirement permanently bars later create authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_retired_rule(latest, incoming, result)))]
pub fn authority_retired(latest: Disposition, incoming: Disposition) -> bool {
    matches!((latest,incoming),(Disposition::Absent,Disposition::Present))
}

/// Only an incoming fence strictly below the latest is stale.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_stale_rule(offered, current, result)))]
pub fn authority_stale(offered: u64, current: u64) -> bool {
    offered < current
}

/// A new Skill sequence needs both a greater sequence and a strictly newer fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_successor_rule(prior, next, previous_fence, offered, result)))]
pub fn skill_successor(prior: Option<u64>, next: Option<u64>, previous_fence: u64, offered: u64) -> bool {
    match (prior,next) { (Some(a), Some(b)) => b > a && offered > previous_fence, _ => false }
}

/// An admitted create also checks the latest create identity even when the first matching row passed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures compare_latest_identity_rule(current, incoming, result)))]
pub fn compare_latest_identity(current: Disposition, incoming: Disposition) -> bool {
    matches!((current,incoming),(Disposition::Present,Disposition::Present))
}

/// A replay identity need only be read for rows with the same fence and disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_coordinate_rule(stored, incoming, result)))]
pub fn same_coordinate(stored: (u64,Disposition), incoming: (u64,Disposition)) -> bool {
    stored.0 == incoming.0 && authority_kind(stored.1,incoming.1)
}

/// The first absent fence may equal a present fence, but cannot precede it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retires_before_rule(first_absent, present, result)))]
pub fn retires_before(first_absent: u64, present: u64) -> bool {
    present <= first_absent
}

/// The original process key omits incarnation one and all invalid or missing observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retains_incarnation_rule(incarnation, result)))]
pub fn retains_incarnation(incarnation: Option<u64>) -> Option<u64> {
    match incarnation { Some(n) if n > 1 => Some(n), _ => None }
}

/// The exact home resource of the Skill owner bars install only when its retained disposition is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removed_home_rule(resource, owner, disposition, result)))]
pub fn removed_home(resource: Resource<'_>, owner: &str, disposition: Disposition) -> bool {
    matches!(disposition, Disposition::Absent) && match resource { Resource::Home(agent) => agent == owner, _ => false }
}

/// Two different Skill operations form a valid ordered pair only when both history coordinates advance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures advance_history_rule(a, b, earlier, later, result)))]
pub fn advance_history(a: Option<u64>, b: Option<u64>, earlier: u64, later: u64) -> bool {
    skill_successor(a,b,earlier,later)
}
