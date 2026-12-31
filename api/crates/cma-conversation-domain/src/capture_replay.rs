//! Whether later committed rows of the same Agent explain an output capture that moved on.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capture_replay_spec.rs");

/// The revision, log head and active turn of one Agent snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapturedHead {
    pub revision: u64,
    pub last_seq: u64,
    pub active_turn: Option<u64>,
}

// Rule — A later revision keeps the output head only with the same status, log head and active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    ensures output_head_kept_rule(before, after, same_status, kept),
))]
pub fn keeps_output_head(before: CapturedHead, after: CapturedHead, same_status: bool) -> bool {
    after.revision > before.revision
        && same_status
        && after.last_seq == before.last_seq
        && after.active_turn == before.active_turn
}

// Rule — A captured prefix stays readable from a longer log whose revision did not go back.
#[cfg_attr(verus_keep_ghost, verus_spec(readable =>
    ensures transcript_prefix_rule(before, current, readable),
))]
pub fn keeps_transcript_prefix(before: CapturedHead, current: CapturedHead) -> bool {
    current.last_seq > before.last_seq && current.revision >= before.revision
}

/// The turn and the pending stop after the rows that were replayed so far.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureReplay {
    pub active_turn: Option<u64>,
    pub pending_stop: bool,
}

/// What one committed row means for a capture. The caller states what the
/// lifecycle table says about its status fields.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEvent {
    IncarnationBoundary,
    Start(u64),
    End(u64),
    Text {
        empty: bool,
    },
    ActiveTurnOnly,
    Status {
        from_current: bool,
        to_stopped: bool,
        allowed: bool,
    },
    Stop {
        allowed: bool,
    },
    Unchanged,
}

// Rule — One committed row changes the turn or the pending stop of a capture, and output rows need a live Agent that may be dispatched and an open turn.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures capture_step_rule(before, writable, sequence, event, next),
))]
pub fn replay_capture_step(
    before: CaptureReplay,
    writable: bool,
    sequence: u64,
    event: CaptureEvent,
) -> Option<CaptureReplay> {
    let writable = writable && !before.pending_stop;
    let mut next = before;
    let accepted = match event {
        CaptureEvent::IncarnationBoundary => false,
        CaptureEvent::Start(turn) => {
            next.active_turn = Some(turn);
            writable && before.active_turn.is_none() && turn == sequence
        }
        CaptureEvent::End(turn) => {
            next.active_turn = None;
            before.active_turn == Some(turn)
        }
        CaptureEvent::Text { empty } => writable && before.active_turn.is_some() && !empty,
        CaptureEvent::ActiveTurnOnly => writable && before.active_turn.is_some(),
        CaptureEvent::Status {
            from_current,
            to_stopped,
            allowed,
        } => {
            next.pending_stop = false;
            from_current
                && if before.pending_stop {
                    to_stopped
                } else {
                    allowed
                }
        }
        CaptureEvent::Stop { allowed } => {
            next.pending_stop = true;
            !before.pending_stop && allowed
        }
        CaptureEvent::Unchanged => true,
    };
    if accepted {
        Some(next)
    } else {
        None
    }
}

// Rule — The replay explains the later snapshot when the active turn agrees and the status agrees, where a pending stop means stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    ensures captured_head_rule(replay, same_status, stopped, active_turn, agrees),
))]
pub fn matches_captured_head(
    replay: CaptureReplay,
    same_status: bool,
    stopped: bool,
    active_turn: Option<u64>,
) -> bool {
    replay.active_turn == active_turn
        && if replay.pending_stop {
            stopped
        } else {
            same_status
        }
}
