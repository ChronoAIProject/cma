//! Decide which Stop a Restart consumed, and whether that Restart still runs for its Agent.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_predecessor_rules_spec.rs");

use super::control_context_rules::{receipt_subject_matches, stored_text, ControlSubject};

/// What the runtime confirmed about one Stop, with its completion time in seconds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopEvidence<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub completed_at: Option<u64>,
}

/// The control receipt of a consumed Stop. A Delete has no reason.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ConsumedStop<'a> {
    pub operation: &'a str,
    pub reason: Option<&'a str>,
    pub subject: ControlSubject<'a>,
    pub revision: i64,
}

/// The stored record of a consumed Stop. Older records name a numbered close instead of the evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartRecord<'a> {
    pub revision: i64,
    pub conversation: &'a str,
    pub trimmed: &'a str,
    pub generation: u64,
    pub closed: u64,
    pub restarted: u64,
    pub close: (Option<&'a str>, Option<&'a str>),
    pub evidence: Option<StopEvidence<'a>>,
    pub stopped_at: Option<u64>,
    pub stop: Option<ConsumedStop<'a>>,
}

/// The present Agent that a record or a Restart must fit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartAgent<'a> {
    pub subject: ControlSubject<'a>,
    pub status: AgentStatus,
    pub revision: u64,
    pub conversation: Option<&'a str>,
}

/// What still has to be shown for a stored record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordStanding {
    Refused,
    Consistent,
    /// The Restart of this record is the present operation and must be qualified.
    Present,
}

// Rule — Two times are in order only when both can be read and the first is not later.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures times_rule(earlier, later, result)))]
pub fn times_ordered(earlier: Option<u64>, later: Option<u64>) -> bool {
    match (earlier, later) {
        (Some(earlier), Some(later)) => earlier <= later,
        _ => false,
    }
}

// Rule — A Restart can consume only an owner Stop of this Agent that was scheduled before it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_consumed_rule(stop, agent, revision, result)))]
pub fn stop_consumed(stop: &ConsumedStop<'_>, agent: &RestartAgent<'_>, revision: i64) -> bool {
    stored_text(stop.reason, "owner")
        && receipt_subject_matches(&stop.subject, &agent.subject, stop.revision, agent.revision)
        && revision > stop.revision
}

// Rule — The consumed operation is that of complete evidence for this Agent, or in an older record that of its receipt with the exact numbered close.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consumed_operation_rule(record, agent, close, result)))]
pub fn consumed_operation<'a>(
    record: &RestartRecord<'a>,
    agent: &ControlSubject<'_>,
    close: Option<(&str, &str)>,
) -> Option<&'a str> {
    if let Some(evidence) = &record.evidence {
        let receipt = match &record.stop {
            Some(stop) => stop.operation == evidence.operation,
            None => true,
        };
        let complete = receipt
            && record.close.0.is_none()
            && record.close.1.is_none()
            && evidence.agent == agent.agent
            && evidence.workspace == agent.workspace
            && evidence.sandbox == agent.sandbox
            && evidence.generation == record.generation
            && !evidence.home.is_empty()
            && !evidence.boot.is_empty()
            && evidence.fence != 0
            && !evidence.operation.is_empty()
            && times_ordered(evidence.completed_at, record.stopped_at);
        return if complete {
            Some(evidence.operation)
        } else {
            None
        };
    }
    match (&record.stop, close) {
        (Some(stop), Some(close)) => {
            if stored_text(record.close.0, close.0) && stored_text(record.close.1, close.1) {
                Some(stop.operation)
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — A later control comes after the record and is another operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures later_control_rule(control, revision, operation, result)))]
pub fn later_control(control: Option<(i64, &str)>, revision: i64, operation: &str) -> bool {
    match control {
        Some(control) => {
            let same = control.1 == operation;
            control.0 > revision && !same
        }
        None => true,
    }
}

// Rule — A record stays consistent under a later revision; at the present one its evidence must be qualified, and an older record needs a starting Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_standing_rule(record, agent, operation, stop, delete, result)))]
pub fn record_standing(
    record: &RestartRecord<'_>,
    agent: &RestartAgent<'_>,
    operation: &str,
    stop: Option<(i64, &str)>,
    delete: Option<(i64, &str)>,
) -> RecordStanding {
    let consistent = record.revision >= 0
        && record.revision as u64 <= agent.revision
        && stored_text(agent.conversation, record.conversation)
        && !record.trimmed.is_empty()
        && record.generation != 0
        && record.closed != 0
        && record.restarted > 0
        && record.closed == record.restarted - 1
        && later_control(stop, record.revision, operation)
        && later_control(delete, record.revision, operation);
    if !consistent {
        RecordStanding::Refused
    } else if (record.revision as u64) < agent.revision {
        RecordStanding::Consistent
    } else if record.evidence.is_some() {
        RecordStanding::Present
    } else if matches!(agent.status, AgentStatus::Starting) {
        RecordStanding::Consistent
    } else {
        RecordStanding::Refused
    }
}
