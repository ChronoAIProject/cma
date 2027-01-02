//! Exact reservation and terminal row plans for a Restart rollback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_rollback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const STOPPED: &str = "stopped";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const FENCING_ROLLBACK: &str = "fencing_rollback";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackGuard {
    Live,
    Deadline,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuardFields {
    pub expiry: &'static str,
    pub deadline: &'static str,
    pub clock: &'static str,
    pub conversion: &'static str,
    pub live: &'static str,
    pub deadline_alternative: Option<&'static str>,
    pub cutoff: Option<(&'static str, &'static str, i64)>,
}

// Rule — A deadline rollback may use a lease covering the hard deadline, but only from the inclusive cutoff. All other reservations require live custody.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures rollback_guard_fields_rule(guard, fields)))]
pub fn guard_fields(guard: RollbackGuard) -> GuardFields {
    let (deadline_alternative, cutoff) = match guard {
        RollbackGuard::Deadline => (Some("$gte"), Some(("$lte", "$subtract", 4_000))),
        RollbackGuard::Live => (None, None),
    };
    GuardFields {
        expiry: "$op_lease.lease_until_ms",
        deadline: "$op_lease.deadline_at_ms",
        clock: "$$NOW",
        conversion: "$toLong",
        live: "$gt",
        deadline_alternative,
        cutoff,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationUpdate {
    ReadClock,
    Write {
        phase: &'static str,
        until: i64,
        extend: bool,
    },
}

// Rule — An initial rollback takes one server time and extends custody by at least the remaining lease. A resumed rollback preserves the stored expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures rollback_reservation_update_rule(initial, expiry, server, plan)))]
pub fn reservation_update(initial: bool, expiry: i64, server: Option<i64>) -> ReservationUpdate {
    let until = if initial {
        let Some(now) = server else {
            return ReservationUpdate::ReadClock;
        };
        let candidate = i128::from(now) + 5_000;
        if candidate > i128::from(i64::MAX) {
            i64::MAX
        } else if candidate > i128::from(expiry) {
            candidate as i64
        } else {
            expiry
        }
    } else {
        expiry
    };
    ReservationUpdate::Write {
        phase: FENCING_ROLLBACK,
        until,
        extend: initial,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoppedRow<'a> {
    pub status: &'static str,
    pub reason: &'static str,
    pub requested: Option<&'a str>,
    pub stopped_at: &'a str,
    pub updated_at: &'a str,
    pub authority: u64,
    pub revision: u64,
    pub clear_debt: bool,
    pub unset: [&'static str; 6],
}

// Rule — The rollback receipt closes only its successor, keeps the higher receiver authority and clears exactly the active Restart fields.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures rollback_stopped_row_rule(revision, authority, at, row)))]
pub fn stopped_row(revision: u64, authority: u64, at: &str) -> Option<StoppedRow<'_>> {
    Some(StoppedRow {
        status: STOPPED,
        reason: "owner",
        requested: None,
        stopped_at: at,
        updated_at: at,
        authority,
        revision: revision.checked_add(1)?,
        clear_debt: true,
        unset: [
            "control_restart_active_v1",
            "control_restart_dispatch_v1",
            "agent_restart_dispatch",
            "restart_rollback_reservation",
            "control_restart_stream_v1",
            "control_restart_relay_predecessor",
        ],
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackCheck {
    ReadAcceptance,
    CheckSource,
    CheckStop,
    Conflict,
    Corrupt,
    Confirmed,
}

// Rule — A missing reservation precedes a damaged acceptance. A missing source or a mismatched Stop is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures rollback_check_rule(reserved, acceptance, source, stopped, step)
))]
pub fn rollback_check(
    reserved: bool,
    acceptance: Option<Result<(), bool>>,
    source: Option<bool>,
    stopped: Option<bool>,
) -> RollbackCheck {
    if !reserved {
        return RollbackCheck::Conflict;
    }
    match acceptance {
        None => return RollbackCheck::ReadAcceptance,
        Some(Err(true)) => return RollbackCheck::Corrupt,
        Some(Err(false)) => return RollbackCheck::Conflict,
        Some(Ok(())) => {}
    }
    match source {
        None => return RollbackCheck::CheckSource,
        Some(false) => return RollbackCheck::Conflict,
        Some(true) => {}
    }
    match stopped {
        None => RollbackCheck::CheckStop,
        Some(false) => RollbackCheck::Conflict,
        Some(true) => RollbackCheck::Confirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackRead<'a, T> {
    Read {
        agent: &'a str,
        fence: i64,
        status: &'static str,
        operation: &'a T,
        finality: &'a T,
    },
    Unconfirmed,
    Applied,
}

// Rule — Read the exact stopped row by receiver authority and both rollback witnesses before accepting a lost commit.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures rollback_read_rule(agent, authority, operation, finality, found, step)))]
pub fn rollback_read<'a, T>(
    agent: &'a str,
    authority: i64,
    operation: &'a T,
    finality: &'a T,
    found: Option<bool>,
) -> RollbackRead<'a, T> {
    match found {
        None => RollbackRead::Read {
            agent,
            fence: authority,
            status: STOPPED,
            operation,
            finality,
        },
        Some(false) => RollbackRead::Unconfirmed,
        Some(true) => RollbackRead::Applied,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationRead<'a, T, L> {
    Read {
        agent: &'a str,
        fence: i64,
        operation: &'a str,
        phase: &'static str,
        reservation: &'a T,
    },
    Unconfirmed,
    DecodeLease,
    Applied(&'a L),
}

// Rule — A lost reservation reply requires the exact stored reservation before decoding or returning its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires rollback_reservation_comparison(reservation, observed, same),
    ensures rollback_reservation_read_rule(agent, fence, operation, reservation, observed, same, lease, step)
))]
pub fn reservation_read<'a, T, L, F: FnOnce(&'a T, &'a T) -> bool>(
    agent: &'a str,
    fence: i64,
    operation: &'a str,
    reservation: &'a T,
    observed: Option<Option<&'a T>>,
    same: F,
    lease: Option<&'a L>,
) -> ReservationRead<'a, T, L> {
    match observed {
        None => ReservationRead::Read {
            agent,
            fence,
            operation,
            phase: FENCING_ROLLBACK,
            reservation,
        },
        Some(Some(stored)) if same(stored, reservation) => match lease {
            None => ReservationRead::DecodeLease,
            Some(held) => ReservationRead::Applied(held),
        },
        Some(_) => ReservationRead::Unconfirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackIdentity<'a> {
    pub operation: &'a str,
    pub effect: &'a str,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub original: u64,
    pub writer: u64,
    pub signed_writer: i64,
    pub signed_authority: i64,
    pub runtime: RollbackRuntime<'a>,
    pub worktree: u64,
    pub conversation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RollbackEvidence<'a> {
    pub active_operation: &'a str,
    pub reserved_operation: Option<&'a str>,
    pub reserved_effect: Option<&'a str>,
    pub reserved_writer: Option<i64>,
    pub reserved_authority: Option<i64>,
    pub authority: u64,
    pub live: u32,
    pub slot: &'a str,
    pub effect: &'a str,
    pub original: u64,
    pub workspace: Option<&'a str>,
    pub runtime: RollbackRuntime<'a>,
    pub retained_runtime: bool,
    pub worktree: u64,
    pub conversation: Option<&'a str>,
}

// Rule — A rollback Stop settles only the reserved operation and higher receiver, with no live processes and the original retained lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures rollback_evidence_rule(expected, observed, valid)))]
pub fn rollback_evidence(expected: RollbackIdentity<'_>, observed: RollbackEvidence<'_>) -> bool {
    observed.active_operation == expected.operation
        && matches!(observed.reserved_operation, Some(op) if op == expected.operation)
        && matches!(observed.reserved_effect, Some(key) if key == expected.effect)
        && observed.reserved_writer == Some(expected.signed_writer)
        && observed.reserved_authority == Some(expected.signed_authority)
        && observed.authority > expected.writer
        && observed.live == 0
        && observed.slot == expected.agent
        && observed.effect == expected.effect
        && observed.original == expected.original
        && matches!(observed.workspace, Some(workspace) if workspace == expected.workspace)
        && observed.runtime.sandbox == expected.runtime.sandbox
        && observed.runtime.generation == expected.runtime.generation
        && observed.runtime.boot == expected.runtime.boot
        && observed.runtime.home == expected.runtime.home
        && observed.retained_runtime
        && observed.worktree == expected.worktree
        && matches!(observed.conversation, Some(id) if id == expected.conversation)
}
