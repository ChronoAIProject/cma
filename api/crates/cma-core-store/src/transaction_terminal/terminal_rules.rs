//! Decide who owns a transaction session when its command or caller ends.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("terminal_rules_spec.rs");

/// Rule — A session is covered by its admission or by its quarantine owner.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures cleanup_covered_rule(admitted, quarantined, covered)))]
pub fn cleanup_covered(admitted: bool, quarantined: bool) -> bool {
    admitted || quarantined
}

/// Rule — A requested guard is armed only while no outer owner covers the session.
#[cfg_attr(verus_keep_ghost, verus_spec(armed => ensures guard_arming_rule(requested, covered, armed)))]
pub fn guard_arming(requested: bool, covered: bool) -> bool {
    requested && !covered
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SessionRelease {
    HandToAdmission,
    EndServerSession,
    ReturnToPool,
}

/// Rule — The admission wins. Otherwise only the armed session itself is ended.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures guard_release_rule(admission, armed_session, release)))]
pub fn guard_release(admission: bool, armed_session: Option<bool>) -> SessionRelease {
    if admission {
        return SessionRelease::HandToAdmission;
    }
    match armed_session {
        Some(true) => SessionRelease::EndServerSession,
        Some(false) | None => SessionRelease::ReturnToPool,
    }
}

/// Rule — Cleanup starts once and only with every owned part present.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures admission_cleanup_rule(session, permits, owned)))]
pub fn admission_cleanup<S, P>(session: Option<S>, permits: Option<P>) -> Option<(S, P)> {
    match (session, permits) {
        (Some(session), Some(permits)) => Some((session, permits)),
        _ => None,
    }
}

/// Rule — Quarantine ends a session only while it owns session, epoch and slot.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures quarantine_cleanup_rule(session, epoch, slot, owned)))]
pub fn quarantine_cleanup<S, E, C>(
    session: Option<S>,
    epoch: Option<E>,
    slot: Option<C>,
) -> Option<(S, E, C)> {
    match (session, epoch, slot) {
        (Some(session), Some(epoch), Some(slot)) => Some((session, epoch, slot)),
        _ => None,
    }
}

/// Rule — A permit number belongs only to the admitted session.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures admitted_permit_rule(same_session, permit, found)))]
pub fn admitted_permit(same_session: bool, permit: Option<u64>) -> Option<u64> {
    if same_session {
        permit
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MemberAdmission {
    pub same_session: bool,
    pub any_member: bool,
    pub this_member: bool,
}

/// Rule — The evidence says whether the admission names anyone, and whether it names this member.
#[cfg_attr(verus_keep_ghost, verus_spec(evidence => ensures member_admission_rule(same_session, members, named, evidence)))]
pub fn member_admission(same_session: bool, members: usize, named: bool) -> MemberAdmission {
    MemberAdmission {
        same_session,
        any_member: members != 0,
        this_member: named,
    }
}

/// Rule — A member is admitted only on its own admitted session.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures member_admitted_rule(evidence, admitted)))]
pub fn member_admitted(evidence: &MemberAdmission) -> bool {
    evidence.same_session && evidence.this_member
}

/// Rule — Only an admission that names other members reports a mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(mismatched => ensures member_mismatched_rule(evidence, mismatched)))]
pub fn member_mismatched(evidence: &MemberAdmission) -> bool {
    evidence.same_session && evidence.any_member && !evidence.this_member
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KillReply {
    Acknowledged,
    Refused,
    DeadlineElapsed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KillCustody {
    ReturnSession,
    RetireEpoch,
}

/// Rule — Only an acknowledged kill makes the session identity reusable.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures kill_custody_rule(reply, custody)))]
pub fn kill_custody(reply: &KillReply) -> KillCustody {
    match reply {
        KillReply::Acknowledged => KillCustody::ReturnSession,
        KillReply::Refused | KillReply::DeadlineElapsed => KillCustody::RetireEpoch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CommandOutcome {
    Succeeded,
    WriteConflict,
    DriverError,
}

/// Rule — A code matters only on failure and 112 is a write conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures command_outcome_rule(failed, code, outcome)))]
pub fn command_outcome(failed: bool, code: Option<i32>) -> CommandOutcome {
    if !failed {
        return CommandOutcome::Succeeded;
    }
    match code {
        Some(112) => CommandOutcome::WriteConflict,
        _ => CommandOutcome::DriverError,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_QUARANTINE_CAPACITY: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const KILL_DEADLINE_NANOS: u64 = 10_000_000_000;

/// Rule — A store may tighten either limit. Keep the entire accepted pair.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures quarantine_capacity_rule(capacity, deadline_nanos, accepted)))]
pub fn quarantine_capacity(capacity: usize, deadline_nanos: u128) -> Option<(usize, u64)> {
    if capacity == 0
        || capacity > DEFAULT_QUARANTINE_CAPACITY
        || deadline_nanos == 0
        || deadline_nanos > KILL_DEADLINE_NANOS as u128
    {
        None
    } else {
        Some((capacity, deadline_nanos as u64))
    }
}

/// How the owner of a quarantined session gives it up.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuarantineEnd {
    /// The caller is finished with its admissions.
    Requested,
    /// The caller was dropped while the session was armed.
    Dropped,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupPermits<P> {
    pub released: Vec<P>,
    pub carried: Vec<P>,
}

/// Rule — A requested quarantine frees every admission before the cleanup starts. A dropped one keeps every admission until the cleanup has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(split => ensures cleanup_permits_rule(end, permits, split)))]
pub fn cleanup_permits<P>(end: QuarantineEnd, permits: Vec<P>) -> CleanupPermits<P> {
    match end {
        QuarantineEnd::Requested => CleanupPermits {
            released: permits,
            carried: Vec::new(),
        },
        QuarantineEnd::Dropped => CleanupPermits {
            released: Vec::new(),
            carried: permits,
        },
    }
}
