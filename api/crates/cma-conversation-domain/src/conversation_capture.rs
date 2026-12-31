//! Follow the retained rows between two captured output heads of one Agent.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conversation_capture_spec.rs");

/// The output head of one captured Agent record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureHead {
    pub revision: u64,
    pub last_seq: u64,
    pub active_turn: Option<u64>,
    pub status: AgentStatus,
}

// Rule — A later recorded revision keeps the output head only with the same status, log position and active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures capture_head_kept_rule(before, after, updated_at, kept)))]
pub fn keeps_output_head(before: CaptureHead, after: CaptureHead, updated_at: &str) -> bool {
    after.revision > before.revision
        && !updated_at.is_empty()
        && same_capture_status(after.status, before.status)
        && after.last_seq == before.last_seq
        && after.active_turn == before.active_turn
}

// Rule — Only a live Agent that has finished starting can append output rows.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures capture_open_rule(status, open)))]
pub fn accepts_captured_rows(status: AgentStatus) -> bool {
    status.is_live() && !matches!(status, AgentStatus::Starting)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CaptureReplayState {
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub pending_stop: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CaptureReplayEvent<'a> {
    IncarnationBoundary,
    Start(u64),
    End(u64),
    Text(&'a str),
    ActiveTurnOnly,
    Status(AgentStatus, AgentStatus),
    Stop,
    Unchanged,
}

// Rule — Apply exactly one retained row to the active turn and status, preserving the pending stop until its matching status row.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures capture_event_rule(before, dispatch_blocked, sequence, event, next),
))]
pub fn replay_capture_event(
    before: CaptureReplayState,
    dispatch_blocked: bool,
    sequence: u64,
    event: CaptureReplayEvent<'_>,
) -> Option<CaptureReplayState> {
    let mut next = before;
    match event {
        CaptureReplayEvent::IncarnationBoundary => return None,
        CaptureReplayEvent::Start(turn) => {
            if dispatch_blocked
                || before.pending_stop
                || !before.status.is_live()
                || before.active_turn.is_some()
                || turn != sequence
            {
                return None;
            }
            next.active_turn = Some(turn);
        }
        CaptureReplayEvent::End(turn) => {
            if before.active_turn != Some(turn) {
                return None;
            }
            next.active_turn = None;
        }
        CaptureReplayEvent::Text(content) => {
            if dispatch_blocked
                || before.pending_stop
                || !before.status.is_live()
                || before.active_turn.is_none()
                || content.is_empty()
            {
                return None;
            }
        }
        CaptureReplayEvent::ActiveTurnOnly => {
            if dispatch_blocked
                || before.pending_stop
                || !before.status.is_live()
                || before.active_turn.is_none()
            {
                return None;
            }
        }
        CaptureReplayEvent::Status(from, to) => {
            if !same_capture_status(from, before.status) {
                return None;
            }
            if before.pending_stop {
                if !matches!(to, AgentStatus::Stopped) {
                    return None;
                }
                next.pending_stop = false;
            } else if before.status.transition(to).is_err() {
                return None;
            }
            next.status = to;
        }
        CaptureReplayEvent::Stop => {
            if before.pending_stop || before.status.transition(AgentStatus::Stopped).is_err() {
                return None;
            }
            next.pending_stop = true;
        }
        CaptureReplayEvent::Unchanged => {}
    }
    Some(next)
}

// Rule — Match the stored status and active turn, treating a retained stop as stopped before its optional status row.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    ensures captured_head_rule(replayed, status, active_turn, agrees),
))]
pub fn matches_captured_head(
    replayed: CaptureReplayState,
    status: AgentStatus,
    active_turn: Option<u64>,
) -> bool {
    let expected = if replayed.pending_stop {
        AgentStatus::Stopped
    } else {
        replayed.status
    };
    same_capture_status(status, expected) && active_turn == replayed.active_turn
}

// Rule — Compare the exact two Agent lifecycle variants.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures capture_status_equal(left, right, equal)))]
pub fn same_capture_status(left: AgentStatus, right: AgentStatus) -> bool {
    left as u8 == right as u8
}
