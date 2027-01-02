//! Which grant still belongs to its custody, and when a pinned receiver may be renewed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::receiver::{
    image_update_grant_generation_matches, receiver_grant_matches, ReceiverGrantCustody,
    ReceiverGrantObservation, TakeoverTarget,
};
use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
include!("receiver_custody_rules_spec.rs");

/// The source that an operation fences, with the two comparisons of a retained runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum GrantSource {
    RetainedRuntime {
        /// The grant names exactly the recorded runtime.
        recorded: bool,
        /// The grant names a runtime that may replace it in a Revive.
        replacement: bool,
    },
    Allocation,
    AgentSlot,
}

/// What the custody of a grant says about the receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum GrantSubject {
    Operation {
        kind: MajorOpKind,
        phase: OpExecPhase,
        generation: u64,
        source: GrantSource,
    },
    /// The grant names exactly the committed receiver of the Active Sandbox.
    Active { committed: bool },
}

/// Rule — A Revive accepts a replacement at its own generation. Another operation on a retained runtime accepts only that runtime. An image update also accepts every earlier nonzero generation, and its rollback the next one instead of its own. Any other allocation accepts only its own. An Agent slot lends no receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures grant_subject_result(observed, subject, named)))]
pub fn grant_subject_named(observed: u64, subject: GrantSubject) -> bool {
    match subject {
        GrantSubject::Active { committed } => committed,
        GrantSubject::Operation {
            kind,
            phase,
            generation,
            source,
        } => match source {
            GrantSource::RetainedRuntime {
                recorded,
                replacement,
            } => {
                if matches!(kind, MajorOpKind::ReviveSandbox) {
                    observed == generation && replacement
                } else {
                    recorded
                }
            }
            GrantSource::Allocation => {
                if matches!(kind, MajorOpKind::UpdateSandboxImage) {
                    image_update_grant_generation_matches(phase, generation, observed)
                } else {
                    observed == generation
                }
            }
            GrantSource::AgentSlot => false,
        },
    }
}

/// Rule — A grant belongs to its custody only if both its owner and its receiver do.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures custody_grant_result(sandbox, custody, grant, subject, matches)))]
pub fn custody_grant_matches(
    sandbox: &str,
    custody: ReceiverGrantCustody<'_>,
    grant: ReceiverGrantObservation<'_>,
    subject: GrantSubject,
) -> bool {
    let observed = grant.generation;
    receiver_grant_matches(sandbox, custody, grant) && grant_subject_named(observed, subject)
}

/// Rule — Two owner tokens name the same owner only if every field agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_owner_result(left, right, same)))]
pub fn same_owner(left: SandboxOwnerToken<'_>, right: SandboxOwnerToken<'_>) -> bool {
    left.protocol == right.protocol
        && left.member == right.member
        && left.epoch == right.epoch
        && left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.boot == right.boot
        && left.home == right.home
}

/// Rule — The observed receiver is the expected one only if owner and handle agree. Without an expected receiver there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_receiver_result(expected, observed, same)))]
pub fn same_receiver(
    expected: Option<(SandboxOwnerToken<'_>, &str)>,
    observed: (SandboxOwnerToken<'_>, &str),
) -> bool {
    match expected {
        Some(expected) => same_owner(expected.0, observed.0) && expected.1 == observed.1,
        None => false,
    }
}

/// Rule — A pinned receiver is renewed only for its acknowledged owner, on the same handle and under its original placement.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures pinned_renewal_result(acknowledged, pinned, handle, pinned_handle, placed, admitted)))]
pub fn pinned_renewal_admitted(
    acknowledged: SandboxOwnerToken<'_>,
    pinned: SandboxOwnerToken<'_>,
    handle: &str,
    pinned_handle: &str,
    placed: bool,
) -> bool {
    same_owner(acknowledged, pinned) && handle == pinned_handle && placed
}

/// Rule — An operation receiver is renewed only inside its scope, with a valid owner and a named handle.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures operation_renewal_result(in_scope, valid_owner, handle, admitted)))]
pub fn operation_renewal_admitted(in_scope: bool, valid_owner: bool, handle: &str) -> bool {
    in_scope && valid_owner && !handle.is_empty()
}

/// Rule — Only an allocation without a Claim and without a controller may still be undispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(unclaimed => ensures unclaimed_allocation_result(target, unclaimed)))]
pub fn unclaimed_allocation(target: TakeoverTarget) -> bool {
    match target {
        TakeoverTarget::Allocation {
            claim_present,
            controller_present,
        } => !claim_present && !controller_present,
        TakeoverTarget::RetainedRuntime | TakeoverTarget::AgentSlot => false,
    }
}

/// Rule — A first confirmation uses only the grant of this member that matches the request.
#[cfg_attr(verus_keep_ghost, verus_spec(usable => ensures confirmable_grant_result(member, holder, matched, usable)))]
pub fn confirmable_grant(member: &str, holder: &str, matched: bool) -> bool {
    member == holder && matched
}

/// Rule — A prepared Revive is not challenged when the grant cannot cover a complete receiver lease. Any other confirmation goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(challenged => ensures challenge_covered_result(prepared, covered, challenged)))]
pub fn challenge_covered(prepared: bool, covered: bool) -> bool {
    !prepared || covered
}

/// Rule — A renewal starts only while the previous grant lives, on the member that holds it and under the same custody.
#[cfg_attr(verus_keep_ghost, verus_spec(starts => ensures pinned_start_result(remaining_ns, member, holder, matched, starts)))]
pub fn pinned_renewal_starts(
    remaining_ns: u128,
    member: &str,
    holder: &str,
    matched: bool,
) -> bool {
    remaining_ns > 0 && member == holder && matched
}

/// What a pinned renewal does with the challenge of its receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedChallenge {
    Conflict,
    Stop,
    Confirm,
}

/// Rule — A lease period that was not asked for is a conflict before anything else. Another owner, a missing nonce and a closed window stop the renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures pinned_challenge_result(accepted, owner, challenged, nonce, window_open, next)))]
pub fn pinned_challenge(
    accepted: bool,
    owner: SandboxOwnerToken<'_>,
    challenged: SandboxOwnerToken<'_>,
    nonce: &str,
    window_open: bool,
) -> PinnedChallenge {
    if !accepted {
        PinnedChallenge::Conflict
    } else if same_owner(owner, challenged) && !nonce.is_empty() && window_open {
        PinnedChallenge::Confirm
    } else {
        PinnedChallenge::Stop
    }
}

/// The remaining times of a late Revive grant in milliseconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LateReviveTimes {
    pub hard: i64,
    pub operation: i64,
    pub placement: i64,
}

/// Rule — A time outside the stored range is bounded to the nearer end of it.
#[cfg_attr(verus_keep_ghost, verus_spec(bounded => ensures bounded_time_result(value, bounded)))]
pub fn bounded_time(value: i128) -> i64 {
    if value > i64::MAX as i128 {
        i64::MAX
    } else if value < i64::MIN as i128 {
        i64::MIN
    } else {
        value as i64
    }
}

/// Rule — The server time of the observation moves on by the local time since then. Each time is bounded to the stored range at every step.
#[cfg_attr(verus_keep_ghost, verus_spec(times => ensures late_revive_times_result(server_ms, elapsed_ms, deadline_at_ms, lease_until_ms, placement_ms, times)))]
pub fn late_revive_times(
    server_ms: i64,
    elapsed_ms: u128,
    deadline_at_ms: i64,
    lease_until_ms: i64,
    placement_ms: u128,
) -> LateReviveTimes {
    let elapsed = if elapsed_ms > i64::MAX as u128 {
        i64::MAX
    } else {
        elapsed_ms as i64
    };
    let clock = bounded_time(server_ms as i128 + elapsed as i128);
    LateReviveTimes {
        hard: bounded_time(deadline_at_ms as i128 - clock as i128),
        operation: bounded_time(lease_until_ms as i128 - clock as i128),
        placement: if placement_ms > i64::MAX as u128 {
            i64::MAX
        } else {
            placement_ms as i64
        },
    }
}

/// Rule — The remaining time of a grant is bounded to what one renewal can carry.
#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures carried_remaining_result(remaining_ms, remaining)))]
pub fn carried_remaining(remaining_ms: u128) -> u64 {
    if remaining_ms > u64::MAX as u128 {
        u64::MAX
    } else {
        remaining_ms as u64
    }
}

/// Rule — A renewal is due at its planned time. Without one it is due at once.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures renewal_due_result(planned, now, due)))]
pub fn renewal_due_at<T>(planned: Option<T>, now: T) -> T {
    match planned {
        Some(planned) => planned,
        None => now,
    }
}

/// Whether one receipt already holds a sample of the server clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerClock<T> {
    Keep(T),
    Read,
}

/// Rule — One receipt reads the server clock once and keeps that sample.
#[cfg_attr(verus_keep_ghost, verus_spec(clock => ensures kept_clock_result(sampled, clock)))]
pub fn kept_clock<T>(sampled: Option<T>) -> ServerClock<T> {
    match sampled {
        Some(sampled) => ServerClock::Keep(sampled),
        None => ServerClock::Read,
    }
}

/// Rule — A late Revive goes on only with the stored Sandbox row, for the same operation and under a placement.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures late_revive_current_result(stored, renews, placement, current)))]
pub fn late_revive_current<P>(stored: bool, renews: bool, placement: Option<P>) -> Option<P> {
    if stored && renews {
        placement
    } else {
        None
    }
}
