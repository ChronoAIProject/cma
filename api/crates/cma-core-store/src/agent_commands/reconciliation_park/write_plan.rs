//! Exact inputs for reconciliation marker, snapshot and dependency writes.

use super::super::reconciliation_reason::Reason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("write_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkMarkerInput<'a, T> {
    pub id: &'a str,
    pub reason: Reason,
    pub command: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub revision: Option<&'a T>,
    pub fallback_revision: &'a T,
    pub sequence: Option<&'a T>,
    pub source: &'a str,
    pub retained_target_loss: Option<Reason>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkMarker<'a, T> {
    pub version: i32,
    pub id: &'a str,
    pub reason: Reason,
    pub parked: bool,
    pub command: &'a str,
    pub agent: Option<&'a str>,
    pub revision: &'a T,
    pub sequence: Option<&'a T>,
    pub source: &'a str,
    pub checked: bool,
    pub recheck: Option<Reason>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_marker_result(&input, &result)))]
pub fn park_marker<T>(input: ParkMarkerInput<'_, T>) -> ParkMarker<'_, T> {
    let checked = input.reason.stop_response_target_loss();
    ParkMarker {
        version: 1,
        id: input.id,
        reason: input.reason,
        parked: input.reason.parked(),
        command: match input.command {
            Some(command) => command,
            None => "",
        },
        agent: input.agent,
        revision: match input.revision {
            Some(revision) => revision,
            None => input.fallback_revision,
        },
        sequence: input.sequence,
        source: input.source,
        checked,
        recheck: if checked {
            Some(input.reason)
        } else {
            input.retained_target_loss
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkClockUpdate<'a, T> {
    pub marker: &'a T,
    pub server_time: &'static str,
    pub retry_minutes: Option<i32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_clock_update_result(reason, marker, &result)))]
pub fn park_clock_update<T>(reason: Reason, marker: &T) -> ParkClockUpdate<'_, T> {
    ParkClockUpdate {
        marker,
        server_time: "$$NOW",
        retry_minutes: if reason.parked() { None } else { Some(1) },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkExactSnapshot<'a, D, T> {
    pub row: &'a D,
    pub id: &'a T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_exact_snapshot_result(row, id, result)))]
pub fn park_exact_snapshot<'a, D, T>(
    row: &'a D,
    id: Option<&'a T>,
) -> Option<ParkExactSnapshot<'a, D, T>> {
    Some(ParkExactSnapshot { row, id: id? })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_dispatch_path_result(result)))]
pub fn park_dispatch_path() -> (&'static str, &'static str, &'static str) {
    ("record", "work", "dispatch")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkFilterMode {
    ExactRetainedRow,
    CurrentDispatch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_filter_mode_result(retained_target_loss, result)))]
pub fn park_filter_mode(retained_target_loss: Option<Reason>) -> ParkFilterMode {
    if retained_target_loss.is_some() {
        ParkFilterMode::ExactRetainedRow
    } else {
        ParkFilterMode::CurrentDispatch
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_exclude_active_result(unchecked, result)))]
pub fn park_exclude_active(unchecked: Option<Reason>) -> bool {
    unchecked.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_modified_once_result(modified, result)))]
pub fn park_modified_once(modified: u64) -> bool {
    modified == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkWrite<'a, D> {
    FenceAgent(&'a D),
    FenceLane(&'a D),
    WriteCommand(&'a D),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_write_order_result(reason, command, agent, lane, result)))]
pub fn park_write_order<'a, D>(
    reason: Reason,
    command: &'a D,
    agent: Option<&'a D>,
    lane: Option<&'a D>,
) -> [Option<ParkWrite<'a, D>>; 3] {
    let (agent_write, lane_write) = if reason.parked() {
        let agent_write = match agent {
            Some(row) => Some(ParkWrite::FenceAgent(row)),
            None => None,
        };
        let lane_write = match lane {
            Some(row) => Some(ParkWrite::FenceLane(row)),
            None => None,
        };
        (agent_write, lane_write)
    } else {
        (None, None)
    };
    [
        agent_write,
        lane_write,
        Some(ParkWrite::WriteCommand(command)),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkEvidenceWrite<'a, D> {
    Fence { row: &'a D, field: &'static str },
    Restore { id: &'a str, field: &'static str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_evidence_write_order_result(row, id, result)))]
pub fn park_evidence_write_order<'a, D>(row: &'a D, id: &'a str) -> [ParkEvidenceWrite<'a, D>; 2] {
    let field = "command_reconciliation_evidence_fence";
    [
        ParkEvidenceWrite::Fence { row, field },
        ParkEvidenceWrite::Restore { id, field },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkDispatchWrite<'a, D, T> {
    pub command: &'a T,
    pub revision: i64,
    pub status: &'a str,
    pub dispatch: &'a D,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_dispatch_write_result(command, revision, status, dispatch, result)))]
pub fn park_dispatch_write<'a, D, T>(
    command: Option<&'a T>,
    revision: Option<i64>,
    status: Option<&'a str>,
    dispatch: &'a D,
) -> Option<ParkDispatchWrite<'a, D, T>> {
    Some(ParkDispatchWrite {
        command: command?,
        revision: revision?,
        status: status?,
        dispatch,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_dependency_increment_result(result)))]
pub fn park_dependency_increment() -> (&'static str, i64) {
    ("command_reconciliation_fence", 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_malformed_reason_result(retained_target_loss, result)))]
pub fn park_malformed_reason(retained_target_loss: Option<Reason>) -> Reason {
    if retained_target_loss.is_some() {
        Reason::InvalidEvidence
    } else {
        Reason::MalformedEnvelope
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkConfirmation {
    pub checked: bool,
    pub retained_reason: Reason,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_confirmation_result(unchecked, result)))]
pub fn park_confirmation(unchecked: Option<Reason>) -> Option<ParkConfirmation> {
    Some(ParkConfirmation {
        checked: true,
        retained_reason: unchecked?,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkReadback<'a> {
    pub command: &'a str,
    pub park_id: &'a str,
    pub seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_readback_result(command, park_id, &result)))]
pub fn park_readback<'a>(command: &'a str, park_id: &'a str) -> ParkReadback<'a> {
    ParkReadback {
        command,
        park_id,
        seconds: 2,
    }
}
