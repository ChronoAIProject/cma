use crate::agent_log_codec::turn::LogEvent;
use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("evidence_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditReadError {
    Driver,
    Unavailable,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyScan {
    Complete,
    Unavailable,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyEvidence<E> {
    Classify(&'static str),
    Verify(E),
}

// Rule — Decide whether any entry may be classified from the completed scan.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures audit_legacy_scan_rule(observation, outcome)))]
pub fn audit_legacy_scan(
    observation: Result<(), AuditReadError>,
) -> Result<LegacyScan, &'static str> {
    match observation {
        Err(AuditReadError::Driver) => Err("database"),
        Err(AuditReadError::Unavailable) => Ok(LegacyScan::Unavailable),
        Err(AuditReadError::Invalid) => Ok(LegacyScan::Invalid),
        Ok(()) => Ok(LegacyScan::Complete),
    }
}

// Rule — Missing command evidence precedes scan failure, then duplicate terminal detection.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures audit_legacy_evidence_rule(evidence, scan, terminals, outcome)))]
pub fn audit_legacy_evidence<E>(
    evidence: Option<E>,
    scan: LegacyScan,
    terminals: u64,
) -> LegacyEvidence<E> {
    let Some(evidence) = evidence else {
        return LegacyEvidence::Classify("evidence_invalid");
    };
    match scan {
        LegacyScan::Invalid => LegacyEvidence::Classify("evidence_invalid"),
        LegacyScan::Unavailable => LegacyEvidence::Classify("evidence_unavailable"),
        LegacyScan::Complete if terminals > 1 => LegacyEvidence::Classify("duplicate_terminal"),
        LegacyScan::Complete => LegacyEvidence::Verify(evidence),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

// Rule — Each stored response status keeps its own audit status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_response_status_rule(status, result)))]
pub fn audit_response_status(status: AgentResponseStatus) -> AuditStatus {
    match status {
        AgentResponseStatus::Queued => AuditStatus::Queued,
        AgentResponseStatus::InProgress => AuditStatus::InProgress,
        AgentResponseStatus::WaitingAction => AuditStatus::WaitingAction,
        AgentResponseStatus::Completed => AuditStatus::Completed,
        AgentResponseStatus::Failed => AuditStatus::Failed,
        AgentResponseStatus::Cancelled => AuditStatus::Cancelled,
    }
}

// Rule — Only an explicit predispatch failure receipt or cancellation is terminal.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures audit_undispatched_rule(status, failure, label)))]
pub fn audit_undispatched(status: AuditStatus, failure: bool) -> &'static str {
    match status {
        AuditStatus::Queued | AuditStatus::WaitingAction => "unfinished",
        AuditStatus::Failed if failure => "receipt_terminal",
        AuditStatus::Cancelled => "receipt_terminal",
        _ => "status_mismatch",
    }
}

// Rule — Deferred evidence is visible without reading the verified status.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures audit_deferred_rule(deferred, outcome)))]
pub fn audit_deferred(deferred: bool) -> Option<&'static str> {
    if deferred {
        Some("evidence_deferred")
    } else {
        None
    }
}

// Rule — Return a verified result only for the same durable status.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures audit_verified_status_rule(durable, observed, label)))]
pub fn audit_verified_status(durable: AuditStatus, observed: Option<AuditStatus>) -> &'static str {
    let Some(observed) = observed else {
        return "evidence_invalid";
    };
    if observed as u8 != durable as u8 {
        "status_mismatch"
    } else if matches!(
        observed,
        AuditStatus::Completed | AuditStatus::Failed | AuditStatus::Cancelled
    ) {
        "verified_terminal"
    } else {
        "unfinished"
    }
}

// Rule — Classify the actual read error; a driver failure aborts the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_read_failure_rule(error, result)))]
pub fn audit_read_failure(error: AuditReadError) -> Result<&'static str, &'static str> {
    match error {
        AuditReadError::Driver => Err("database"),
        AuditReadError::Unavailable => Ok("evidence_unavailable"),
        AuditReadError::Invalid => Ok("evidence_invalid"),
    }
}

// Rule — Distinguish absent Agent rows from corrupt Agent records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_agent_rule(observation, result)))]
pub fn audit_agent<A, E>(observation: Option<Result<A, E>>) -> Result<A, &'static str> {
    match observation {
        None => Err("evidence_missing"),
        Some(Err(_)) => Err("evidence_invalid"),
        Some(Ok(agent)) => Ok(agent),
    }
}

// Rule — Count only a terminal entry that belongs to this exact command turn.
#[cfg_attr(verus_keep_ghost, verus_spec(increment => ensures audit_terminal_count_rule(expected, terminal, increment)))]
pub fn audit_terminal_count(expected: u64, terminal: Option<u64>) -> bool {
    terminal == Some(expected)
}

// Rule — Extract the turn from any of the three log terminal kinds.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures audit_terminal_turn_rule(event, terminal)))]
pub fn audit_terminal_turn(event: LogEvent) -> Option<u64> {
    match event {
        LogEvent::TurnCompleted(turn) => Some(turn),
        LogEvent::TurnInterrupted(turn) => Some(turn),
        LogEvent::TurnFailed(turn) => Some(turn),
        LogEvent::TurnStarted(_) | LogEvent::Stopped | LogEvent::Deleted | LogEvent::Other => None,
    }
}

// Rule — An undispatched command's retained default sequence is zero.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures audit_dispatch_turn_rule(dispatch, turn)))]
pub fn audit_dispatch_turn(dispatch: Option<u64>) -> u64 {
    dispatch.unwrap_or(0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AuditAgentQuery<'a> {
    pub field: &'static str,
    pub id: &'a str,
    pub max_ms: u64,
}

// Rule — The audit observes exactly the requested Agent by primary key, within its original bound.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures audit_agent_query_rule(id, query)))]
pub fn audit_agent_query(id: &str) -> AuditAgentQuery<'_> {
    AuditAgentQuery {
        field: "_id",
        id,
        max_ms: 1000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuditEvidenceSource<S> {
    Certified(S),
    Legacy,
    ClassifyAll(&'static str),
}

// Rule — Only absence of a certified source permits a legacy scan.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures audit_evidence_source_rule(source, outcome)))]
pub fn audit_evidence_source<S>(
    source: Result<Option<S>, AuditReadError>,
) -> Result<AuditEvidenceSource<S>, &'static str> {
    match source {
        Ok(Some(certified)) => Ok(AuditEvidenceSource::Certified(certified)),
        Ok(None) => Ok(AuditEvidenceSource::Legacy),
        Err(error) => match audit_read_failure(error) {
            Ok(label) => Ok(AuditEvidenceSource::ClassifyAll(label)),
            Err(error) => Err(error),
        },
    }
}

// Rule — A failed observation clears the evidence of its command, and cleared evidence never returns.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures audit_observed_evidence_rule(evidence, observed, kept)))]
pub fn audit_observed_evidence<T, E>(evidence: Option<T>, observed: Result<(), E>) -> Option<T> {
    match observed {
        Ok(()) => evidence,
        Err(_) => None,
    }
}

/// The observed class of a failure before an audit can read its evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredAuditFailure {
    Driver,
    Unavailable,
    OtherDomain,
}

// Rule — A driver failure ends the audit. A store unavailable error marks unavailable evidence, and every other domain failure marks invalid evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures audit_evidence_failure_rule(observed, error)))]
pub fn audit_evidence_failure(observed: StoredAuditFailure) -> AuditReadError {
    match observed {
        StoredAuditFailure::Driver => AuditReadError::Driver,
        StoredAuditFailure::Unavailable => AuditReadError::Unavailable,
        StoredAuditFailure::OtherDomain => AuditReadError::Invalid,
    }
}
