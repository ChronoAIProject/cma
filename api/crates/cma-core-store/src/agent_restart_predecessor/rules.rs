//! Decide which Stop a Restart consumed, and whether that Restart still runs for its Agent.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_control_receipt::rules::{receipt_subject_matches, ControlSubject},
};

/// What the runtime confirmed about one Stop. The time stands as its text and in seconds.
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
    pub completed: &'a str,
    pub completed_at: Option<u64>,
}

/// A later runtime of the same Sandbox on which the stopped slot stayed closed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LaterRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

/// What an accepted Restart continues.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartOrigin<'a> {
    pub conversation: &'a str,
    pub trimmed: &'a str,
    pub evidence: StopEvidence<'a>,
    pub runtime: Option<LaterRuntime<'a>>,
}

/// One accepted Restart. An unreadable time is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AcceptedRestart<'a> {
    pub operation: &'a str,
    pub agent: &'a str,
    pub worktree: &'a str,
    pub revision: u64,
    pub incarnation: u64,
    pub stop_operation: &'a str,
    pub accepted_at: Option<u64>,
    pub origin: Option<RestartOrigin<'a>>,
}

/// The control receipt of a consumed Stop. A Delete has no reason.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ConsumedStop<'a> {
    pub operation: &'a str,
    pub reason: Option<&'a str>,
    pub subject: ControlSubject<'a>,
    pub requested_at: Option<u64>,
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
    pub incarnation: Option<u64>,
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

// Rule — Two proofs of a Stop are the same only when every stored value is equal, the time as its text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_rule(left, right, result)))]
pub fn same_evidence(left: &StopEvidence<'_>, right: &StopEvidence<'_>) -> bool {
    left.agent == right.agent
        && left.workspace == right.workspace
        && left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.home == right.home
        && left.boot == right.boot
        && left.operation == right.operation
        && left.fence == right.fence
        && left.completed == right.completed
}

// Rule — A Restart records its Stop only without a Delete, for the same Agent and operation, for an owner request made before the Stop ended, and with its times in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_admitted_rule(accepted, stop, delete, stopped_at, result)))]
pub fn record_admitted(
    accepted: &AcceptedRestart<'_>,
    stop: Option<&ConsumedStop<'_>>,
    delete: Option<&ConsumedStop<'_>>,
    stopped_at: Option<u64>,
) -> Option<(i64, u64)> {
    let origin = accepted.origin?;
    let evidence = &origin.evidence;
    let requested = match stop {
        Some(stop) => {
            stored_text(stop.reason, "owner")
                && stop.subject.agent == evidence.agent
                && stop.subject.workspace == evidence.workspace
                && stop.subject.sandbox == evidence.sandbox
                && stop.subject.worktree == accepted.worktree
                && times_ordered(stop.requested_at, evidence.completed_at)
                && stop.operation == evidence.operation
        }
        None => true,
    };
    if requested
        && delete.is_none()
        && evidence.agent == accepted.agent
        && evidence.operation == accepted.stop_operation
        && times_ordered(evidence.completed_at, stopped_at)
        && times_ordered(stopped_at, accepted.accepted_at)
        && accepted.revision <= i64::MAX as u64
        && accepted.incarnation > 1
    {
        Some((accepted.revision as i64, accepted.incarnation - 1))
    } else {
        None
    }
}

// Rule — A record belongs to a Restart only with its revision, conversation, next incarnation and exact Stop, and never with a numbered close.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_matches_rule(record, accepted, result)))]
pub fn record_matches(record: &RestartRecord<'_>, accepted: &AcceptedRestart<'_>) -> bool {
    let (Some(origin), Some(evidence)) = (&accepted.origin, &record.evidence) else {
        return false;
    };
    let receipt = match &record.stop {
        Some(stop) => stop.operation == accepted.stop_operation,
        None => true,
    };
    receipt
        && record.revision >= 0
        && record.revision as u64 == accepted.revision
        && record.conversation == origin.conversation
        && record.generation == origin.evidence.generation
        && accepted.incarnation > 0
        && record.closed == accepted.incarnation - 1
        && record.restarted == accepted.incarnation
        && record.close.0.is_none()
        && record.close.1.is_none()
        && same_evidence(evidence, &origin.evidence)
        && origin.evidence.agent == accepted.agent
        && origin.evidence.operation == accepted.stop_operation
        && times_ordered(origin.evidence.completed_at, record.stopped_at)
        && times_ordered(record.stopped_at, accepted.accepted_at)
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
    close: (&str, &str),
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
    match &record.stop {
        Some(stop) => {
            if stored_text(record.close.0, close.0) && stored_text(record.close.1, close.1) {
                Some(stop.operation)
            } else {
                None
            }
        }
        None => None,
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

// Rule — A later runtime keeps the Sandbox and the home of the Stop, with a higher generation and another named boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures later_runtime_rule(runtime, evidence, result)))]
pub fn later_runtime(runtime: &Option<LaterRuntime<'_>>, evidence: &StopEvidence<'_>) -> bool {
    match runtime {
        Some(runtime) => {
            let rebooted = !runtime.boot.is_empty() && runtime.boot != evidence.boot;
            rebooted
                && runtime.sandbox == evidence.sandbox
                && runtime.home == evidence.home
                && runtime.generation > evidence.generation
        }
        None => true,
    }
}

// Rule — A running Restart keeps its source only for the restarting Agent, under its own lease, after the Stop that it names and with the stored record.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recorded.requires(()),
        forall |yes: bool| !(#[trigger] recorded.ensures((), yes) && recorded.ensures((), !yes)),
    ensures restart_source_rule(agent, lease, accepted, source, recorded, result),
))]
pub fn restart_source<S, F: FnOnce() -> bool>(
    agent: &RestartAgent<'_>,
    lease: &LeaseObservation<'_>,
    accepted: &AcceptedRestart<'_>,
    source: S,
    recorded: F,
) -> Option<S> {
    let Some(origin) = &accepted.origin else {
        return None;
    };
    let evidence = &origin.evidence;
    let running = matches!(agent.status, AgentStatus::Restarting)
        && matches!(lease.kind, MajorOpKind::RestartAgent)
        && lease.fence >= lease.origin
        && !accepted.operation.is_empty()
        && accepted.operation == lease.id;
    let next = match agent.incarnation {
        Some(incarnation) => accepted.incarnation > 1 && incarnation == accepted.incarnation - 1,
        None => false,
    };
    let same_agent = accepted.agent == agent.subject.agent
        && accepted.worktree == agent.subject.worktree
        && accepted.revision > 0
        && accepted.revision <= agent.revision
        && !origin.trimmed.is_empty()
        && stored_text(agent.conversation, origin.conversation);
    let after_stop = evidence.agent == agent.subject.agent
        && evidence.workspace == agent.subject.workspace
        && evidence.sandbox == agent.subject.sandbox
        && later_runtime(&origin.runtime, evidence)
        && !evidence.operation.is_empty()
        && evidence.operation == accepted.stop_operation
        && evidence.fence > 0
        && evidence.fence < lease.origin;
    if running && next && same_agent && after_stop && recorded() {
        Some(source)
    } else {
        None
    }
}
