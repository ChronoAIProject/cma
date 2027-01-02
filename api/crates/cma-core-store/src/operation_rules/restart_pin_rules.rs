//! Restart dispatch pin predicates and retained ledger qualification.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_pin_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinClock {
    pub cutoff: i64,
    pub lease_clock: &'static str,
    pub lease_comparison: &'static str,
    pub cutoff_comparison: &'static str,
    pub clock_conversion: &'static str,
}

// Rule — Pinning requires a signed cutoff with strict server-time comparisons against both the lease and cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures restart_pin_clock_rule(deadline, plan)))]
pub fn pin_clock(deadline: i64) -> Option<PinClock> {
    Some(PinClock {
        cutoff: deadline.checked_sub(4_000)?,
        lease_clock: "$$NOW",
        lease_comparison: "$gt",
        cutoff_comparison: "$gt",
        clock_conversion: "$toLong",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinEffect<'a, P> {
    Conflict,
    Create,
    Decode(&'a P),
    Confirm { fence: u64, stream: Option<u128> },
}

// Rule — Inspect the stored or new effect only on the admitted runtime. A qualified effect replaces only the write fence and clears the predecessor output stream.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures restart_pin_effect_rule(runtime, stored, qualified, writer, plan)
))]
pub fn pin_effect<'a, P>(
    runtime: bool,
    stored: Option<&'a P>,
    qualified: Option<bool>,
    writer: u64,
) -> PinEffect<'a, P> {
    if !runtime {
        return PinEffect::Conflict;
    }
    match qualified {
        Some(false) => PinEffect::Conflict,
        Some(true) => PinEffect::Confirm {
            fence: writer,
            stream: None,
        },
        None => match stored {
            Some(pinned) => PinEffect::Decode(pinned),
            None => PinEffect::Create,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartRecordStep {
    ReadAcceptance,
    ReadLease,
    CheckSource,
    DecodeOpen,
    CheckLedger,
    Conflict,
    Corrupt,
    Stored,
}

// Rule — Only a running Agent reads its Restart record. Missing acceptance, lease, source and inconsistent ledger are decided in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures restart_record_step_rule(running, acceptance, lease, source, open, ledger, step)
))]
pub fn restart_record_step(
    running: bool,
    acceptance: Option<bool>,
    lease: Option<bool>,
    source: Option<bool>,
    open: bool,
    ledger: Option<bool>,
) -> RestartRecordStep {
    if !running {
        return RestartRecordStep::Conflict;
    }
    match acceptance {
        None => return RestartRecordStep::ReadAcceptance,
        Some(false) => return RestartRecordStep::Corrupt,
        Some(true) => {}
    }
    match lease {
        None => return RestartRecordStep::ReadLease,
        Some(false) => return RestartRecordStep::Corrupt,
        Some(true) => {}
    }
    match source {
        None => return RestartRecordStep::CheckSource,
        Some(false) => return RestartRecordStep::Corrupt,
        Some(true) => {}
    }
    if !open {
        return RestartRecordStep::DecodeOpen;
    }
    match ledger {
        None => RestartRecordStep::CheckLedger,
        Some(false) => RestartRecordStep::Corrupt,
        Some(true) => RestartRecordStep::Stored,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorStep {
    ReadStop,
    ReadConsumedOperation,
    CheckStanding,
    ReadActive,
    Consistent,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredecessorStanding {
    Refused,
    Consistent,
    Present,
}

// Rule — An absent predecessor is permitted. A present record must validate revision, optional Stop, consumed operation, and current standing before checking live acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures restart_predecessor_step_rule(revision, stop, consumed, standing, active, step)
))]
pub fn predecessor_step(
    revision: Option<bool>,
    stop: Option<bool>,
    consumed: Option<bool>,
    standing: Option<PredecessorStanding>,
    active: Option<bool>,
) -> PredecessorStep {
    match revision {
        None => return PredecessorStep::Consistent,
        Some(false) => return PredecessorStep::Refused,
        Some(true) => {}
    }
    match stop {
        None => return PredecessorStep::ReadStop,
        Some(false) => return PredecessorStep::Refused,
        Some(true) => {}
    }
    match consumed {
        None => return PredecessorStep::ReadConsumedOperation,
        Some(false) => return PredecessorStep::Refused,
        Some(true) => {}
    }
    match standing {
        None => PredecessorStep::CheckStanding,
        Some(PredecessorStanding::Refused) => PredecessorStep::Refused,
        Some(PredecessorStanding::Consistent) => PredecessorStep::Consistent,
        Some(PredecessorStanding::Present) => match active {
            None => PredecessorStep::ReadActive,
            Some(false) => PredecessorStep::Refused,
            Some(true) => PredecessorStep::Consistent,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PinIdentity<'a> {
    pub operation: &'a str,
    pub origin: u64,
    pub writer: u64,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub effect: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StoredPin<'a> {
    pub operation: &'a str,
    pub write_fence: u64,
    pub provenance_fence: u64,
    pub sandbox: &'a str,
    pub workspace: Option<&'a str>,
    pub slot: &'a str,
    pub conversation: &'a str,
    pub effect: &'a str,
    pub attachment_key: &'a str,
    pub attachment_slot: &'a str,
    pub resume: Option<&'a str>,
    pub attachment_sealed: bool,
    pub stream: Option<u128>,
    pub payload_sha256: &'a str,
    pub computed_sha256: Option<&'a str>,
}

// Rule — Preserve every original effect coordinate and the exact attachment, including its conversation and digest. An older writer may be replaced only within the admitted fence interval.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_pin_identity_rule(expected, stored, valid)))]
pub fn pin_identity(expected: PinIdentity<'_>, stored: StoredPin<'_>) -> bool {
    expected.operation == stored.operation
        && expected.origin <= stored.write_fence
        && stored.write_fence <= expected.writer
        && stored.provenance_fence == expected.origin
        && expected.sandbox == stored.sandbox
        && matches!(stored.workspace, Some(workspace) if workspace == expected.workspace)
        && expected.agent == stored.slot
        && matches!(expected.conversation, Some(id) if id == stored.conversation)
        && expected.effect == stored.effect
        && stored.attachment_key == stored.effect
        && stored.attachment_slot == stored.slot
        && matches!(stored.resume, Some(id) if id == stored.conversation)
        && stored.attachment_sealed
        && !matches!(stored.stream, Some(0))
        && matches!(stored.computed_sha256, Some(digest) if digest == stored.payload_sha256)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinCommit<'a, P> {
    Unchanged,
    Committed(&'a P),
    Unknown(&'a P),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinConfirmation<'a, P> {
    Unchanged,
    ReadMajority(&'a P),
    Unconfirmed,
    Dispatch(&'a P),
}

// Rule — A matched write alone permits no dispatch. Require commit or compare the raw majority postimage under the original custody predicate.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires restart_pin_comparison(commit, expected, observed, same),
    ensures restart_pin_confirmation_rule(commit, expected, observed, same, step)
))]
pub fn pin_confirmation<'a, 'row, P, T, F: FnOnce(&'row T, &'row T) -> bool>(
    commit: PinCommit<'a, P>,
    expected: &'row T,
    observed: Option<Option<&'row T>>,
    same: F,
) -> PinConfirmation<'a, P> {
    match commit {
        PinCommit::Unchanged => PinConfirmation::Unchanged,
        PinCommit::Committed(pin) => PinConfirmation::Dispatch(pin),
        PinCommit::Unknown(pin) => match observed {
            None => PinConfirmation::ReadMajority(pin),
            Some(Some(stored)) if same(stored, expected) => PinConfirmation::Dispatch(pin),
            Some(_) => PinConfirmation::Unconfirmed,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartOpen<'a> {
    pub operation: &'a str,
    pub incarnation: Option<u64>,
    pub slot: &'a str,
    pub sealed: bool,
    pub resume: Option<&'a str>,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartOpenDebt<'a> {
    pub open: bool,
    pub operation: &'a str,
    pub digest: &'a str,
}

// Rule — The sealed Open request carries the exact slot and the next retained conversation incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_open_matches_rule(agent, incarnation, conversation, open, valid)))]
pub fn restart_open_matches(
    agent: &str,
    incarnation: u64,
    conversation: Option<&str>,
    open: RestartOpen<'_>,
) -> bool {
    incarnation > 1
        && open.incarnation == Some(incarnation)
        && open.slot == agent
        && open.sealed
        && matches!((open.resume, conversation), (Some(reopened), Some(expected)) if reopened == expected)
}

// Rule — A dispatched Open must match the retained conversation and exact single cleanup debt. Before dispatch, the ledger must carry no cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures restart_open_ledger_rule(agent, incarnation, conversation, open, debt_count, debt, effect_recorded, valid)))]
pub fn restart_open_ledger(
    agent: &str,
    incarnation: u64,
    conversation: &str,
    open: Option<RestartOpen<'_>>,
    debt_count: usize,
    debt: Option<RestartOpenDebt<'_>>,
    effect_recorded: bool,
) -> bool {
    let Some(open) = open else {
        return debt_count == 0;
    };
    restart_open_matches(agent, incarnation, Some(conversation), open)
        && debt_count == 1
        && matches!(debt, Some(debt) if debt.open
            && debt.operation == open.operation && debt.digest == open.digest)
        && !effect_recorded
}

// Rule — The Restart worker reads active work only for a Restarting Agent with no pending Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures restart_work_entry_rule(restarting, requested_stop, allowed)))]
pub fn restart_work_entry(restarting: bool, requested_stop: bool) -> bool {
    restarting && !requested_stop
}
