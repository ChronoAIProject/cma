//! Decide which receiver challenges share one member write and what each one learns.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("challenge_rules_spec.rs");

/// What one challenge learns from the shared write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChallengeReply {
    Lease,
    RetryAlone,
    Refused,
    Unanswered,
}

/// Rule — A challenge joins the waiting write only if that write waits no longer than the challenge itself and does not already renew the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(joins => ensures challenge_joins_result(write_beyond_challenge_ns, first, agent, queued, joins)))]
pub fn challenge_joins(
    write_beyond_challenge_ns: i128,
    first: &str,
    agent: &str,
    queued: bool,
) -> bool {
    write_beyond_challenge_ns <= 0 && first != agent && !queued
}

/// Rule — A challenge whose caller has gone takes no place in the write. Every other one follows the first challenge, which keeps position 0, and the peers already taken.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures peer_position_result(closed, peers, position)))]
pub fn peer_position(closed: bool, peers: usize) -> Option<usize> {
    if closed {
        None
    } else {
        peers.checked_add(1)
    }
}

/// Rule — A committed write answers only the positions that have a lease. A confirmed abort sends each challenge back to its own renewal, and any other failure refuses all of them.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures challenge_reply_result(committed, position, reply)))]
pub fn challenge_reply(committed: Result<Option<usize>, ()>, position: usize) -> ChallengeReply {
    match committed {
        Ok(Some(leases)) if position < leases => ChallengeReply::Lease,
        Ok(Some(_)) => ChallengeReply::Unanswered,
        Ok(None) => ChallengeReply::RetryAlone,
        Err(()) => ChallengeReply::Refused,
    }
}
