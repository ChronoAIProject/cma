//! Which certified facts settle one admitted command, and which original rows must prove them.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The rows of one command, and the active rows shared by the commands of one audit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COMMAND_BYTES: usize = 4 * 1024 * 1024;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUDIT_BYTES: usize = 8 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SourceFormat {
    Legacy,
    Segmented,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SourceRead {
    Refused,
    Legacy,
    Certified,
}

/// Evidence is certified only for the exact Agent of the supplied row, and only in segmented form.
/// The format is read after the Agent agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    requires
        forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
        format.requires(()),
    ensures command_evidence_source_rule(stored, agent, equal, format, read),
))]
pub fn source_read<'a, A, E, F, G>(
    stored: &'a A,
    agent: &'a A,
    equal: F,
    format: G,
) -> Result<SourceRead, E>
where
    F: Fn(&'a A, &'a A) -> bool,
    G: FnOnce() -> Result<SourceFormat, E>,
{
    if !equal(stored, agent) {
        return Ok(SourceRead::Refused);
    }
    match format() {
        Ok(SourceFormat::Legacy) => Ok(SourceRead::Legacy),
        Ok(SourceFormat::Segmented) => Ok(SourceRead::Certified),
        Err(error) => Err(error),
    }
}

/// The dispatch names the Agent of this head, or the operation that the fact records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchLink<'a> {
    Agent(&'a str, &'a str),
    Operation(u64, u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(linked => ensures
    command_evidence_dispatch_rule(link, linked),
))]
pub fn dispatch_linked(link: DispatchLink<'_>) -> bool {
    match link {
        DispatchLink::Agent(dispatched, head) => dispatched == head,
        DispatchLink::Operation(dispatched, recorded) => dispatched == recorded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TurnRecord<'a, T> {
    pub turn: u64,
    pub facts: &'a T,
}

/// The stored turn is the requested one and equals every current record of that turn. A turn that
/// has not ended is the active one.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
    ensures command_evidence_turn_rule(turn, stored, ended, active, completed, equal, current),
))]
pub fn turn_current<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    turn: u64,
    stored: TurnRecord<'a, T>,
    ended: bool,
    active: Option<TurnRecord<'a, T>>,
    completed: Option<TurnRecord<'a, T>>,
    equal: F,
) -> bool {
    if stored.turn != turn {
        return false;
    }
    let active_agrees = match active {
        Some(active) => (ended && active.turn != turn) || equal(active.facts, stored.facts),
        None => ended,
    };
    let completed_agrees = match completed {
        Some(completed) => completed.turn != turn || equal(completed.facts, stored.facts),
        None => true,
    };
    active_agrees && completed_agrees
}

/// Only a message can fail before its delivery is written.
#[cfg_attr(verus_keep_ghost, verus_spec(point => ensures
    command_evidence_prewrite_rule(message, failure, point),
))]
pub fn prewrite_point(message: bool, failure: Option<u64>) -> Option<u64> {
    if message {
        failure
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovalState {
    pub epoch: u64,
    pub live: bool,
    pub runtime: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalScope {
    Unneeded,
    Pending,
    Closed(u64),
    Contradiction,
}

/// An open message turn has a pending approval of its own epoch. A later epoch closes that scope
/// only when the runtime of the dispatch is gone.
#[cfg_attr(verus_keep_ghost, verus_spec(scope => ensures
    command_evidence_approval_scope_rule(open_message, turn, generation, state, scope),
))]
pub fn approval_scope(
    open_message: bool,
    turn: u64,
    generation: u64,
    state: ApprovalState,
) -> ApprovalScope {
    if !open_message {
        return ApprovalScope::Unneeded;
    }
    if state.epoch == turn {
        return ApprovalScope::Pending;
    }
    let same_runtime = match state.runtime {
        Some(runtime) => runtime == generation,
        None => false,
    };
    if state.epoch > turn && !(state.live && same_runtime) {
        ApprovalScope::Closed(state.epoch)
    } else {
        ApprovalScope::Contradiction
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovalFact<'a> {
    pub id: &'a str,
    pub request: Option<u64>,
    pub turn: Option<u64>,
    pub epoch: u64,
}

/// A pending approval is stored under its own ID and was requested in this turn and epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(request => ensures
    command_evidence_approval_fact_rule(turn, key, fact, request),
))]
pub fn approval_request(turn: u64, key: &str, fact: ApprovalFact<'_>) -> Option<u64> {
    let requested_here = match fact.turn {
        Some(requested) => requested == turn,
        None => false,
    };
    if fact.epoch == turn && requested_here && fact.id == key {
        fact.request
    } else {
        None
    }
}

/// The original row at a pending approval requests exactly that approval.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures
    command_evidence_approval_row_rule(pending, requested, proved),
))]
pub fn approval_row_proves(pending: Option<&str>, requested: Option<&str>) -> bool {
    match (pending, requested) {
        (Some(pending), Some(requested)) => pending == requested,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PointSource {
    Refused,
    Sealed,
    Active,
}

/// A point is within the log. Rows before the active segment are read from their seal.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures
    command_evidence_point_rule(sequence, first_active, last, source),
))]
pub fn point_source(sequence: u64, first_active: i64, last: i64) -> PointSource {
    if sequence == 0 || last < 0 || sequence > last as u64 {
        PointSource::Refused
    } else if first_active >= 0 && sequence < first_active as u64 {
        PointSource::Sealed
    } else {
        PointSource::Active
    }
}

/// Retained rows stay within their byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures
    command_evidence_budget_rule(retained, size, limit, total),
))]
pub fn retained_bytes(retained: usize, size: usize, limit: usize) -> Option<usize> {
    let total = retained.checked_add(size)?;
    if total <= limit {
        Some(total)
    } else {
        None
    }
}

/// Every requested point was found once.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    command_evidence_complete_rule(found, requested, complete),
))]
pub fn points_complete(found: usize, requested: usize) -> bool {
    found == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EvidenceFailure {
    Driver,
    Domain,
    Missing,
    Contradiction,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AuditOutcome {
    Stop,
    Report,
    Corrupt,
}

/// A driver failure ends an audit of several commands. Any other failure belongs to its own command,
/// and absent or contradicting evidence is reported as corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures
    command_evidence_audit_rule(failure, outcome),
))]
pub fn audit_outcome(failure: EvidenceFailure) -> AuditOutcome {
    match failure {
        EvidenceFailure::Driver => AuditOutcome::Stop,
        EvidenceFailure::Domain => AuditOutcome::Report,
        EvidenceFailure::Missing | EvidenceFailure::Contradiction => AuditOutcome::Corrupt,
    }
}
