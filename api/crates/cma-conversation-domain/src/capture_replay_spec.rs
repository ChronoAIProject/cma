use cma_sandbox_domain::status::{agent_edge, agent_live};

verus! {

pub open spec fn capture_event_allowed(
    before: CaptureReplayState, dispatch_blocked: bool, sequence: u64, event: CaptureReplayEvent,
) -> bool {
    let writable = !dispatch_blocked && !before.pending_stop && agent_live(before.status, true);
    match event {
        CaptureReplayEvent::IncarnationBoundary => false,
        CaptureReplayEvent::Start(turn) => writable && before.active_turn is None && turn == sequence,
        CaptureReplayEvent::End(turn) => before.active_turn == Some(turn),
        CaptureReplayEvent::Text(content) => writable && before.active_turn is Some && content@.len() > 0,
        CaptureReplayEvent::ActiveTurnOnly => writable && before.active_turn is Some,
        CaptureReplayEvent::Status(from, to) => from == before.status && (
            (before.pending_stop && to is Stopped)
                || (!before.pending_stop && agent_edge(from, to))
        ),
        CaptureReplayEvent::Stop => !before.pending_stop && agent_edge(before.status, AgentStatus::Stopped),
        CaptureReplayEvent::Unchanged => true,
    }
}

pub open spec fn capture_event_rule(
    before: CaptureReplayState, dispatch_blocked: bool, sequence: u64,
    event: CaptureReplayEvent, result: Option<CaptureReplayState>,
) -> bool {
    let status = match event { CaptureReplayEvent::Status(_, status) => status, _ => before.status };
    let pending_stop = event is Stop || (before.pending_stop && !(event is Status));
    let active_turn = match event {
        CaptureReplayEvent::Start(turn) => Some(turn),
        CaptureReplayEvent::End(_) => None,
        _ => before.active_turn,
    };
    (result is Some) == capture_event_allowed(before, dispatch_blocked, sequence, event)
        && match result {
            Some(after) => after.status == status && after.pending_stop == pending_stop
                && after.active_turn == active_turn,
            None => true,
        }
}

pub open spec fn capture_head_kept_rule(
    before: CaptureHead, after: CaptureHead, updated_at: &str, kept: bool,
) -> bool {
    kept == (before.revision < after.revision && updated_at@.len() > 0
        && after == CaptureHead { revision: after.revision, ..before })
}

pub open spec fn capture_open_rule(status: AgentStatus, open: bool) -> bool {
    open == (status is Ready || status is Working || status is WaitingApproval || status is Paused)
}

pub open spec fn captured_head_rule(
    replayed: CaptureReplayState, status: AgentStatus, active_turn: Option<u64>, agrees: bool,
) -> bool {
    agrees == (active_turn == replayed.active_turn
        && ((!replayed.pending_stop && status == replayed.status) || (replayed.pending_stop && status is Stopped)))
}

pub open spec fn capture_status_equal(left: AgentStatus, right: AgentStatus, equal: bool) -> bool {
    equal == (left == right)
}

}
