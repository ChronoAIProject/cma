verus! {

pub open spec fn output_head_kept_rule(before: CapturedHead, after: CapturedHead, same_status: bool, kept: bool) -> bool {
    kept == (before.revision < after.revision && same_status
        && after == (CapturedHead { revision: after.revision, ..before }))
}

pub open spec fn transcript_prefix_rule(before: CapturedHead, current: CapturedHead, readable: bool) -> bool {
    readable == (before.last_seq < current.last_seq && !(current.revision < before.revision))
}

pub open spec fn capture_step_allowed(before: CaptureReplay, writable: bool, sequence: u64, event: CaptureEvent) -> bool {
    match event {
        CaptureEvent::IncarnationBoundary => false,
        CaptureEvent::Start(turn) => writable && !before.pending_stop && before.active_turn is None && turn == sequence,
        CaptureEvent::End(turn) => before.active_turn == Some(turn),
        CaptureEvent::Text { empty } => writable && !before.pending_stop && before.active_turn is Some && !empty,
        CaptureEvent::ActiveTurnOnly => writable && !before.pending_stop && before.active_turn is Some,
        CaptureEvent::Status { from_current, to_stopped, allowed } => from_current
            && (before.pending_stop && to_stopped || !before.pending_stop && allowed),
        CaptureEvent::Stop { allowed } => !before.pending_stop && allowed,
        CaptureEvent::Unchanged => true,
    }
}

pub open spec fn capture_step_rule(
    before: CaptureReplay, writable: bool, sequence: u64, event: CaptureEvent, next: Option<CaptureReplay>,
) -> bool {
    match next {
        None => !capture_step_allowed(before, writable, sequence, event),
        Some(after) => {
            &&& capture_step_allowed(before, writable, sequence, event)
            &&& after.pending_stop == (event is Stop || before.pending_stop && !(event is Status))
            &&& after.active_turn == match event {
                CaptureEvent::Start(turn) => Some(turn),
                CaptureEvent::End(_) => None,
                _ => before.active_turn,
            }
        },
    }
}

pub open spec fn captured_head_rule(
    replay: CaptureReplay, same_status: bool, stopped: bool, active_turn: Option<u64>, agrees: bool,
) -> bool {
    agrees == (active_turn == replay.active_turn
        && (replay.pending_stop && stopped || !replay.pending_stop && same_status))
}

}
