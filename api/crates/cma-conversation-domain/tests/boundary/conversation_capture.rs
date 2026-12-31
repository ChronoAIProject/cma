use cma_conversation_domain::conversation_capture::{
    accepts_captured_rows, keeps_output_head, matches_captured_head, replay_capture_event,
    CaptureHead, CaptureReplayEvent, CaptureReplayState,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn output_head_and_open_status_are_exact() {
    let before = CaptureHead {
        revision: 4,
        last_seq: 9,
        active_turn: Some(3),
        status: AgentStatus::Working,
    };
    let later = CaptureHead {
        revision: 5,
        ..before
    };
    assert!(keeps_output_head(before, later, "at"));
    assert!(!keeps_output_head(before, later, ""));
    assert!(!keeps_output_head(before, before, "at"));
    for changed in [
        CaptureHead {
            last_seq: 10,
            ..later
        },
        CaptureHead {
            active_turn: None,
            ..later
        },
        CaptureHead {
            status: AgentStatus::Ready,
            ..later
        },
    ] {
        assert!(!keeps_output_head(before, changed, "at"));
    }
    assert!(accepts_captured_rows(AgentStatus::Paused));
    assert!(!accepts_captured_rows(AgentStatus::Starting));
    assert!(!accepts_captured_rows(AgentStatus::Stopped));
}

#[test]
fn capture_replay_uses_original_turn_and_stop() {
    let before = CaptureReplayState {
        status: AgentStatus::Working,
        active_turn: Some(3),
        pending_stop: false,
    };
    assert!(replay_capture_event(before, false, 4, CaptureReplayEvent::End(2)).is_none());
    let closed = replay_capture_event(before, true, 4, CaptureReplayEvent::End(3)).unwrap();
    assert!(matches_captured_head(closed, AgentStatus::Working, None));

    let stopped = replay_capture_event(before, false, 4, CaptureReplayEvent::Stop).unwrap();
    assert!(stopped.pending_stop);
    assert!(matches_captured_head(
        stopped,
        AgentStatus::Stopped,
        Some(3)
    ));
    assert!(!matches_captured_head(
        stopped,
        AgentStatus::Working,
        Some(3)
    ));
    assert!(!matches_captured_head(stopped, AgentStatus::Stopped, None));
    assert!(replay_capture_event(stopped, false, 5, CaptureReplayEvent::Text("x")).is_none());
    assert!(replay_capture_event(stopped, false, 5, CaptureReplayEvent::Stop).is_none());
    assert!(replay_capture_event(
        stopped,
        false,
        5,
        CaptureReplayEvent::Status(AgentStatus::Ready, AgentStatus::Stopped),
    )
    .is_none());

    let status = replay_capture_event(
        stopped,
        false,
        5,
        CaptureReplayEvent::Status(AgentStatus::Working, AgentStatus::Stopped),
    )
    .unwrap();
    assert!(!status.pending_stop);
    assert!(matches_captured_head(status, AgentStatus::Stopped, Some(3)));
}
