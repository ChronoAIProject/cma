//! Decide what a stored adoption witness proves about the current Agent and its lease.

use crate::agent_log_storage::{
    publication_admission::rules::{request_valid, DigestKind, Fingerprint, Request},
    rollout_slots::rules::slot_fingerprint_matches,
};
use crate::rules::segment_digest_shape;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum State {
    Admitted,
    Published,
    Retired,
}

/// The stored witness beside its parsed times.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredWitness<'a> {
    pub version: i64,
    pub lineage: Fingerprint<'a>,
    pub source: Fingerprint<'a>,
    pub effect: Fingerprint<'a>,
    pub request: Request<'a>,
    pub expires: Option<u64>,
    pub appended: Option<u64>,
}

/// The Agent position that a witness names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Position<'a> {
    pub incarnation: &'a str,
    pub revision: u64,
    pub last_seq: u64,
}

/// The compared fields of one operation lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LeaseFacts<'a> {
    pub fence: u64,
    pub owner: &'a str,
    pub expires_at: Option<&'a str>,
}

/// The state that decides whether one publication is still pending.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StepFacts<'a> {
    pub status: AgentStatus,
    pub operation: Option<(MajorOpKind, OpExecPhase)>,
    /// The operation of the original open receipt.
    pub original_open: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub stopping: Option<&'a str>,
    pub deleted_at: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseTime {
    Open,
    Ended,
    Unknown,
}

/// A digest is needed only after the cheaper fields agree.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceMatch {
    Differs,
    Unreadable,
    Matches,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplacementFence {
    Refuse,
    Unreadable,
    Allow,
    CheckLineage,
}

// Rule — A stored witness is version one with its own key, three full digests, two readable times and a valid request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_shape_rule(witness, key, result)))]
pub fn witness_accepted(witness: &StoredWitness<'_>, key: &str) -> bool {
    witness.version == 1
        && witness.request.key == key
        && full_digest(&witness.lineage)
        && full_digest(&witness.source)
        && full_digest(&witness.effect)
        && witness.expires.is_some()
        && request_valid(&witness.request, witness.appended.is_some())
}

// Rule — A witness digest is generic and has 32 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_digest_rule(digest, result)))]
pub fn full_digest(digest: &Fingerprint<'_>) -> bool {
    segment_digest_shape(
        matches!(digest.kind, DigestKind::Generic),
        digest.bytes.len(),
    )
}

// Rule — A lease is open before its recorded second and ended from it; an unreadable time proves neither.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_time_rule(expires, now, result)))]
pub fn lease_time(expires: Option<u64>, now: Option<u64>) -> LeaseTime {
    match (expires, now) {
        (Some(expires), Some(now)) => {
            if now < expires {
                LeaseTime::Open
            } else {
                LeaseTime::Ended
            }
        }
        _ => LeaseTime::Unknown,
    }
}

// Rule — A publication may end at the earlier of its lease and its deadline, but not before 1970.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_expiry_rule(lease_until_ms, deadline_at_ms, result)))]
pub fn expiry_ms(lease_until_ms: i64, deadline_at_ms: i64) -> Option<u64> {
    let ends = if lease_until_ms <= deadline_at_ms {
        lease_until_ms
    } else {
        deadline_at_ms
    };
    if ends >= 0 {
        Some(ends as u64)
    } else {
        None
    }
}

// Rule — A retry is the same operation only with the same key, fingerprint and time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_operation_rule(stored, given, result)))]
pub fn operation_matches(stored: &Request<'_>, given: &Request<'_>) -> bool {
    stored.key == given.key
        && slot_fingerprint_matches(&stored.digest, &given.digest)
        && stored.appended_at == given.appended_at
}

// Rule — An admitted witness continues only the unchanged Agent under the same live lease of this worker.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |expires: &'a str, now: &'a str| #[trigger] later.requires((expires, now)),
        crate::rules::answers_once_each(later),
    ensures witness_source_rule(state, witness, held, current, lease, holder, now, later, result)
))]
#[allow(clippy::too_many_arguments)]
pub fn source_current<'a, F: Fn(&'a str, &'a str) -> bool>(
    state: State,
    witness: &Position<'a>,
    held: (u64, &'a str),
    current: &Position<'a>,
    lease: Option<LeaseFacts<'a>>,
    holder: &str,
    now: &'a str,
    later: F,
) -> bool {
    let Some(lease) = lease else {
        return false;
    };
    let same_end = match lease.expires_at {
        Some(expires_at) => expires_at == held.1,
        None => false,
    };
    matches!(state, State::Admitted)
        && same_position(witness, current)
        && lease.fence == held.0
        && lease.owner == holder
        && same_end
        && later(held.1, now)
}

// Rule — The same position has the same incarnation, revision and last sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_position_rule(witness, current, result)))]
pub fn same_position(witness: &Position<'_>, current: &Position<'_>) -> bool {
    witness.incarnation == current.incarnation
        && witness.revision == current.revision
        && witness.last_seq == current.last_seq
}

// Rule — A published row is the witnessed source only with the same position, digest, fence and lease end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_match_rule(witness, current, digests, held, lease, result)))]
pub fn source_match(
    witness: &Position<'_>,
    current: &Position<'_>,
    digests: (&Fingerprint<'_>, Option<&Fingerprint<'_>>),
    held: (u64, &str),
    lease: Option<LeaseFacts<'_>>,
) -> SourceMatch {
    if !same_position(witness, current) {
        return SourceMatch::Differs;
    }
    let Some(digest) = digests.1 else {
        return SourceMatch::Unreadable;
    };
    let same_lease = match lease {
        Some(lease) => match lease.expires_at {
            Some(expires_at) => lease.fence == held.0 && expires_at == held.1,
            None => false,
        },
        None => false,
    };
    if slot_fingerprint_matches(digests.0, digest) && same_lease {
        SourceMatch::Matches
    } else {
        SourceMatch::Differs
    }
}

// Rule — A new attempt replaces only a retired witness of the same incarnation, sequence and effect under a later revision and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_replacement_rule(state, witness, current, effects, fence, lease_fence, result)))]
pub fn replacement_permitted(
    state: State,
    witness: &Position<'_>,
    current: &Position<'_>,
    effects: (&Fingerprint<'_>, Option<&Fingerprint<'_>>),
    fence: u64,
    lease_fence: Option<u64>,
) -> bool {
    let same_effect = match effects.1 {
        Some(effect) => slot_fingerprint_matches(effects.0, effect),
        None => false,
    };
    let later_fence = match lease_fence {
        Some(held) => held > fence,
        None => false,
    };
    matches!(state, State::Retired)
        && current.revision > witness.revision
        && current.last_seq == witness.last_seq
        && current.incarnation == witness.incarnation
        && same_effect
        && later_fence
}

// Rule — A published witness needs no fence and an admitted one refuses it; a retired one needs the same effect and then its lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_fence_rule(state, adoption, witness, current, effects, result)))]
pub fn replacement_fence(
    state: State,
    adoption: bool,
    witness: &Position<'_>,
    current: &Position<'_>,
    effects: (&Fingerprint<'_>, Option<&Fingerprint<'_>>),
) -> ReplacementFence {
    match state {
        State::Admitted => ReplacementFence::Refuse,
        State::Published => ReplacementFence::Allow,
        State::Retired => {
            if !adoption
                || current.incarnation != witness.incarnation
                || current.last_seq != witness.last_seq
            {
                return ReplacementFence::Refuse;
            }
            match effects.1 {
                None => ReplacementFence::Unreadable,
                Some(effect) => {
                    if slot_fingerprint_matches(effects.0, effect) {
                        ReplacementFence::CheckLineage
                    } else {
                        ReplacementFence::Refuse
                    }
                }
            }
        }
    }
}

// Rule — The logs take the positions directly after the witnessed sequence and end at the new last sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_logs_rule(expected, count, last, result)))]
pub fn log_positions(expected: u64, count: usize, last: u64) -> Option<Vec<u64>> {
    let end = expected.checked_add(count as u64)?;
    if end != last {
        return None;
    }
    let mut positions = Vec::with_capacity(count);
    let mut next = expected;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end == expected + count, expected <= next <= end, positions@.len() == next - expected,
            forall |i: int| 0 <= i < positions@.len() ==> #[trigger] positions@[i] == expected + i + 1,
        decreases end - next,
    ))]
    while next < end {
        next += 1;
        positions.push(next);
    }
    Some(positions)
}

// Rule — A startup publication is an executing Start with its original open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_step_rule(step, result)))]
pub fn startup_step(step: &StepFacts<'_>) -> bool {
    matches!(step.status, AgentStatus::Starting)
        && step.original_open.is_some()
        && matches!(
            step.operation,
            Some((MajorOpKind::StartAgent, OpExecPhase::Executing))
        )
}

// Rule — Only an Agent that is neither stopping nor deleted has a pending step: its startup, or an executing Restart of a known conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_step_rule(step, result)))]
pub fn step_pending(step: &StepFacts<'_>) -> bool {
    let restart = matches!(step.status, AgentStatus::Restarting)
        && step.conversation.is_some()
        && matches!(
            step.operation,
            Some((MajorOpKind::RestartAgent, OpExecPhase::Executing))
        );
    step.stopping.is_none() && step.deleted_at.is_none() && (startup_step(step) || restart)
}

// Rule — An admitted witness blocks the next claim, and a retired one while adoption is off.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures witness_claim_rule(state, adoption, result)))]
pub fn claim_blocked(state: Option<State>, adoption: bool) -> bool {
    match state {
        Some(State::Admitted) => true,
        Some(State::Retired) => !adoption,
        Some(State::Published) | None => false,
    }
}

/// A live lease permits publication. Its readable complement permits retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseUse {
    Publish,
    Retire,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ServerLease {
    pub fence: i64,
    pub purpose: LeaseUse,
}

// Rule — A server check always carries the exact representable fence and the original purpose.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures adoption_server_lease_rule(fence, purpose, plan)))]
pub fn server_lease(fence: u64, purpose: LeaseUse) -> Option<ServerLease> {
    if fence > i64::MAX as u64 {
        return None;
    }
    Some(ServerLease {
        fence: fence as i64,
        purpose,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EffectFields<L> {
    pub lease: Option<L>,
    pub fence: u64,
    pub revision: u64,
    pub updated_at: String,
}

// Rule — The effect identity drops exactly the volatile lease, fence, revision and update time.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures adoption_effect_fields_rule(&fields)))]
pub fn canonical_effect<L>() -> EffectFields<L> {
    EffectFields {
        lease: None,
        fence: 0,
        revision: 0,
        updated_at: String::new(),
    }
}

// Rule — Only an admitted witness can change to published.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures adoption_published_state_rule(state, next)))]
pub fn published_state(state: State) -> Option<State> {
    match state {
        State::Admitted => Some(State::Published),
        State::Published | State::Retired => None,
    }
}
