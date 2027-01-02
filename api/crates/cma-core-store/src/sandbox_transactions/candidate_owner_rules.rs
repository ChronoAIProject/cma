//! Decide which other members may have ended while they hold Sandbox operations of one scope.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("candidate_owner_rules_spec.rs");

/// What a stored Sandbox operation must be so that the end of its holder matters here.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForeignHolders<'a> {
    pub shards: &'a [u16],
    pub statuses: (&'static str, &'static str, &'static str, &'static str),
    pub phases: (&'static str, &'static str),
    /// The holder is not this member.
    pub not_member: &'a str,
    /// The lease ends later than this time.
    pub live_after_ms: i64,
}

// Rule — Only a scope with shards asks for holders, and only for those of its own shards that hold a live operation under another name.
#[cfg_attr(verus_keep_ghost, verus_spec(asked => ensures foreign_holders_rule(shards, member, now_ms, asked)))]
pub fn foreign_holders<'a>(
    shards: &'a [u16],
    member: &'a str,
    now_ms: i64,
) -> Option<ForeignHolders<'a>> {
    if shards.is_empty() {
        return None;
    }
    Some(ForeignHolders {
        shards,
        statuses: ("provisioning", "pausing", "reviving", "rotating"),
        phases: ("executing", "fencing_rollback"),
        not_member: member,
        live_after_ms: now_ms,
    })
}

/// The stored fields that prove the end of several members.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedMembers<'a, M> {
    pub members: &'a [M],
    /// This field must hold a text that is not empty.
    pub ended_by: &'static str,
    pub text_type: &'static str,
    /// The server must have reached this time.
    pub expired: &'static str,
}

// Rule — Without a named holder no member is read. A named one has ended only when its row names what ended it and its time has run out at the server.
#[cfg_attr(verus_keep_ghost, verus_spec(asked => ensures ended_members_rule(members, asked)))]
pub fn ended_members<M>(members: &[M]) -> Option<EndedMembers<'_, M>> {
    if members.is_empty() {
        return None;
    }
    Some(EndedMembers {
        members,
        ended_by: "terminated_by_incarnation",
        text_type: "string",
        expired: "expires_at",
    })
}
