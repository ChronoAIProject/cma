use cma_conversation_domain::conversation_capture::{
    accepts_captured_rows, keeps_output_head, matches_captured_head, replay_capture_event, same_capture_status,
    CaptureHead, CaptureReplayEvent, CaptureReplayState,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_capture_head_kept(after: CaptureHead) {
    let before = CaptureHead { revision: 4, last_seq: 9, active_turn: Some(3), status: AgentStatus::Working };
    let actual = keeps_output_head(before, after, "at");
    let later = keeps_output_head(before, CaptureHead { revision: 5, ..before }, "at");
    let same = keeps_output_head(before, before, "at");
    let unstamped = keeps_output_head(before, CaptureHead { revision: 5, ..before }, "");
    let appended = keeps_output_head(before, CaptureHead { revision: 5, last_seq: 10, ..before }, "at");
    proof {
        reveal_strlit("at");
        reveal_strlit("");
    }
    assert(actual ==> after.last_seq == 9 && after.active_turn == Some(3u64) && after.status is Working);
    assert(later && !same && !unstamped && !appended); // checks capture_head_kept_rule with conversation_capture_client::check_capture_head_kept in conversation_capture::output_head_and_open_status_are_exact
}

pub fn check_capture_open(status: AgentStatus) {
    let actual = accepts_captured_rows(status);
    let working = accepts_captured_rows(AgentStatus::Working);
    let starting = accepts_captured_rows(AgentStatus::Starting);
    let stopped = accepts_captured_rows(AgentStatus::Stopped);
    assert((actual ==> !(status is Starting) && !(status is Deleted)) && working && !starting && !stopped); // checks capture_open_rule with conversation_capture_client::check_capture_open in conversation_capture::output_head_and_open_status_are_exact
}

pub fn check_capture_event(
    before: CaptureReplayState, blocked: bool, row: u64, turn: u64,
) {
    let start = replay_capture_event(before, blocked, row, CaptureReplayEvent::Start(turn));
    let working = CaptureReplayState {
        status: AgentStatus::Working, active_turn: Some(3), pending_stop: false,
    };
    let closed = replay_capture_event(working, true, 4, CaptureReplayEvent::End(3));
    let different_turn = replay_capture_event(working, false, 4, CaptureReplayEvent::End(2));
    let stopped = replay_capture_event(working, false, 4, CaptureReplayEvent::Stop);
    let pending = CaptureReplayState { pending_stop: true, ..working };
    let text_after_stop = replay_capture_event(pending, false, 5, CaptureReplayEvent::Text("x"));
    let mismatched_status = replay_capture_event(pending, false, 5,
        CaptureReplayEvent::Status(AgentStatus::Ready, AgentStatus::Stopped));
    let status_change = replay_capture_event(pending, false, 5,
        CaptureReplayEvent::Status(AgentStatus::Working, AgentStatus::Stopped));
    let ghost preserves_start = start is Some ==> {
        let after = start->Some_0;
        row == turn && !blocked && after.active_turn == Some(turn) && after.status == before.status
    };
    let ghost exact_stop = stopped is Some && stopped->Some_0.pending_stop
        && stopped->Some_0.active_turn == Some(3) && stopped->Some_0.status == AgentStatus::Working
        && status_change is Some && !status_change->Some_0.pending_stop
        && status_change->Some_0.status == AgentStatus::Stopped;
    let ghost closes = closed is Some && closed->Some_0.active_turn is None && different_turn is None;
    let ghost refuses = text_after_stop is None && mismatched_status is None;
    assert(preserves_start && closes && exact_stop && refuses); // checks capture_event_rule with conversation_capture_client::check_capture_event in conversation_capture::capture_replay_uses_original_turn_and_stop
}

pub fn check_captured_head(state: CaptureReplayState, status: AgentStatus, turn: Option<u64>) {
    let actual = matches_captured_head(state, status, turn);
    let pending = CaptureReplayState { status: AgentStatus::Working, active_turn: Some(3), pending_stop: true };
    let matches = matches_captured_head(pending, AgentStatus::Stopped, Some(3));
    let old_status = matches_captured_head(pending, AgentStatus::Working, Some(3));
    let other_turn = matches_captured_head(pending, AgentStatus::Stopped, Some(4));
    assert((actual ==> turn == state.active_turn) && matches && !old_status && !other_turn); // checks captured_head_rule with conversation_capture_client::check_captured_head in conversation_capture::capture_replay_uses_original_turn_and_stop
}

pub fn check_capture_status_equal(left: AgentStatus, right: AgentStatus) {
    let same = same_capture_status(left, right);
    let exact = same_capture_status(AgentStatus::Working, AgentStatus::Working);
    let different = same_capture_status(AgentStatus::Working, AgentStatus::WaitingApproval);
    assert(same == (left == right) && exact && !different); // checks capture_status_equal with conversation_capture_client::check_capture_status_equal in conversation_capture::capture_replay_uses_original_turn_and_stop
}

}
