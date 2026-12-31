use cma_conversation_domain::capture_replay::{
    keeps_output_head, keeps_transcript_prefix, matches_captured_head, replay_capture_step,
    CaptureEvent, CaptureReplay, CapturedHead,
};

const HEAD: CapturedHead = CapturedHead {
    revision: 3,
    last_seq: 9,
    active_turn: Some(7),
};
const OPEN: CaptureReplay = CaptureReplay {
    active_turn: Some(3),
    pending_stop: false,
};
const IDLE: CaptureReplay = CaptureReplay {
    active_turn: None,
    pending_stop: false,
};
const STOPPING: CaptureReplay = CaptureReplay {
    active_turn: Some(3),
    pending_stop: true,
};

#[test]
fn a_capture_keeps_its_head_or_its_prefix() {
    let later = CapturedHead {
        revision: 4,
        ..HEAD
    };
    assert!(keeps_output_head(HEAD, later, true));
    assert!(!keeps_output_head(HEAD, later, false));
    assert!(!keeps_output_head(HEAD, HEAD, true));
    for changed in [
        CapturedHead {
            last_seq: 10,
            ..later
        },
        CapturedHead {
            active_turn: None,
            ..later
        },
    ] {
        assert!(!keeps_output_head(HEAD, changed, true));
    }
    let longer = CapturedHead {
        last_seq: 10,
        active_turn: None,
        ..HEAD
    };
    assert!(keeps_transcript_prefix(HEAD, longer));
    assert!(!keeps_transcript_prefix(HEAD, later));
    assert!(!keeps_transcript_prefix(
        HEAD,
        CapturedHead {
            revision: 2,
            ..longer
        }
    ));
}

#[test]
fn replayed_rows_keep_the_original_turn_and_stop() {
    let step = |before, event| replay_capture_step(before, true, 5, event);
    assert_eq!(
        step(IDLE, CaptureEvent::Start(5)),
        Some(CaptureReplay {
            active_turn: Some(5),
            pending_stop: false
        })
    );
    assert_eq!(step(IDLE, CaptureEvent::Start(4)), None);
    assert_eq!(step(OPEN, CaptureEvent::Start(5)), None);
    assert_eq!(step(OPEN, CaptureEvent::End(3)), Some(IDLE));
    assert_eq!(step(OPEN, CaptureEvent::End(2)), None);
    assert_eq!(step(IDLE, CaptureEvent::End(3)), None);
    assert_eq!(step(OPEN, CaptureEvent::IncarnationBoundary), None);
    assert_eq!(step(STOPPING, CaptureEvent::Unchanged), Some(STOPPING));

    let text = CaptureEvent::Text { empty: false };
    assert_eq!(step(OPEN, text), Some(OPEN));
    assert_eq!(step(OPEN, CaptureEvent::Text { empty: true }), None);
    for output in [text, CaptureEvent::ActiveTurnOnly] {
        assert_eq!(step(OPEN, output), Some(OPEN));
        assert_eq!(step(IDLE, output), None);
        assert_eq!(step(STOPPING, output), None);
        assert_eq!(replay_capture_step(OPEN, false, 5, output), None);
    }

    let status = |from_current, to_stopped, allowed| CaptureEvent::Status {
        from_current,
        to_stopped,
        allowed,
    };
    assert_eq!(step(OPEN, status(true, false, true)), Some(OPEN));
    assert_eq!(step(OPEN, status(true, true, false)), None);
    assert_eq!(step(OPEN, status(false, false, true)), None);
    assert_eq!(step(STOPPING, status(true, true, false)), Some(OPEN));
    assert_eq!(step(STOPPING, status(true, false, true)), None);
    assert_eq!(step(STOPPING, status(false, true, true)), None);
    assert_eq!(
        step(OPEN, CaptureEvent::Stop { allowed: true }),
        Some(STOPPING)
    );
    assert_eq!(step(OPEN, CaptureEvent::Stop { allowed: false }), None);
    assert_eq!(step(STOPPING, CaptureEvent::Stop { allowed: true }), None);

    assert!(matches_captured_head(OPEN, true, false, Some(3)));
    assert!(!matches_captured_head(OPEN, false, true, Some(3)));
    assert!(!matches_captured_head(OPEN, true, false, None));
    assert!(matches_captured_head(STOPPING, false, true, Some(3)));
    assert!(!matches_captured_head(STOPPING, true, false, Some(3)));
}
