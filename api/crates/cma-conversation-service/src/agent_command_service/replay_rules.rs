//! Which command an entry of a replayed history belongs to.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("replay_rules_spec.rs");

use super::admission_rules::Work;
use super::reading_rules::{same_holder, Holder};

/// One command with the dispatch that the worker has written for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Dispatched<'a> {
    pub command: &'a str,
    pub holder: Holder<'a>,
    pub work: Work,
    pub response: Option<&'a str>,
    pub target_turn: Option<u64>,
    pub claimed_command: &'a str,
    pub claimed_agent: &'a str,
    pub operation: u64,
    pub turn: u64,
    pub fenced_at: &'a str,
}

// Rule — A history window belongs to the held Agent only with the same identifier and creation time.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_window_rule(window, window_created_at, agent, created_at, same)))]
pub fn same_window(window: &str, window_created_at: &str, agent: &str, created_at: &str) -> bool {
    window == agent && window_created_at == created_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartedTurn<'a> {
    pub command: &'a str,
    pub holder: Holder<'a>,
    pub turn: u64,
    pub sequence: u64,
    pub appended_at: &'a str,
}

// Rule — A started turn belongs to the message that was dispatched at the same time for the same turn, Agent and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures turn_command_rule(saved, seen, own)))]
pub fn turn_command(saved: Dispatched<'_>, seen: StartedTurn<'_>) -> bool {
    saved.command == seen.command
        && same_holder(saved.holder, seen.holder)
        && matches!(saved.work, Work::Message)
        && saved.turn == seen.turn
        && seen.sequence == seen.turn
        && saved.claimed_command == seen.command
        && saved.claimed_agent == seen.holder.agent
        && saved.fenced_at == seen.appended_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SteeringMessage<'a> {
    pub holder: Holder<'a>,
    pub operation: u64,
    pub appended_at: &'a str,
}

// Rule — A steering message belongs to the steering that was dispatched at the same time for this operation, into an earlier turn that the command names.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures steering_command_rule(saved, seen, own)))]
pub fn steering_command(saved: Dispatched<'_>, seen: SteeringMessage<'_>) -> bool {
    let into_turn = match saved.target_turn {
        Some(target) => target == saved.turn,
        None => false,
    };
    same_holder(saved.holder, seen.holder)
        && matches!(saved.work, Work::Steer)
        && saved.response.is_none()
        && saved.operation == seen.operation
        && saved.turn < seen.operation
        && into_turn
        && saved.claimed_command == saved.command
        && saved.claimed_agent == seen.holder.agent
        && saved.fenced_at == seen.appended_at
}

// Rule — A phase of a read is logged when it was completed. The whole read is logged also when it was dropped.
#[cfg_attr(verus_keep_ghost, verus_spec(logged => ensures logs_phase_rule(completed, phase, logged)))]
pub fn logs_phase(completed: bool, phase: &str) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        ::vstd::prelude::reveal_strlit("total");
    }
    completed || phase == "total"
}

// Rule — The correlation value of an observation is exactly 64 lower-case hexadecimal characters.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observation_hash_rule(hash, valid)))]
pub fn observation_hash(hash: &[u8]) -> bool {
    if hash.len() != 64 {
        return false;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant hash@.len() == 64, at <= 64, forall|n: int| 0 <= n < at ==> #[trigger] lower_hex(hash@[n]),
        decreases 64 - at,
    ))]
    while at < 64 {
        let byte = hash[at];
        if !((byte >= b'0' && byte <= b'9') || (byte >= b'a' && byte <= b'f')) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!lower_hex(hash@[at as int]));
            }
            return false;
        }
        at += 1;
    }
    true
}
