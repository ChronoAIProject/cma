use super::{open_send, rules::*, SendState};

const SENDS: [(SendState, OpenSend); 4] = [
    (SendState::Fenced, OpenSend::Fenced),
    (SendState::Unclear, OpenSend::Unclear),
    (SendState::Received, OpenSend::Received),
    (SendState::Closed, OpenSend::Closed),
];

#[test]
fn every_send_state_keeps_its_name() {
    for (state, send) in SENDS {
        assert_eq!(open_send(state), send);
    }
}

#[test]
fn a_probe_holds_for_an_approval_or_an_open_send_without_a_question() {
    use HoldReason::{ApprovalPending, DeliveryUncertain};
    for (send, silent, asked) in [
        (OpenSend::Fenced, Some(DeliveryUncertain), None),
        (OpenSend::Unclear, Some(DeliveryUncertain), None),
        (OpenSend::Received, None, None),
        (
            OpenSend::Closed,
            Some(DeliveryUncertain),
            Some(DeliveryUncertain),
        ),
    ] {
        for (can_ask, hold) in [(false, silent), (true, asked)] {
            for status in [None, Some("in_progress"), Some("queued")] {
                assert_eq!(early_hold(status, send, can_ask), hold);
            }
            let approval = early_hold(Some("waiting_action"), send, can_ask);
            assert_eq!(approval, Some(ApprovalPending));
        }
    }
}

#[test]
fn every_hold_keeps_its_reported_reason() {
    assert_eq!(
        hold_name(HoldReason::DeliveryUncertain),
        "delivery_uncertain"
    );
    assert_eq!(hold_name(HoldReason::ApprovalPending), "approval_pending");
}

#[test]
fn only_a_terminal_question_looks_past_the_stop_of_an_unreceived_send() {
    for (for_terminal, not_received) in [(false, false), (false, true), (true, false)] {
        assert_eq!(unconfirmed_turn(for_terminal, not_received, Some(21)), None);
    }
    assert_eq!(unconfirmed_turn(true, true, Some(21)), Some(21));
    assert_eq!(unconfirmed_turn(true, true, None), None);
}

#[test]
fn a_turn_is_quiet_after_its_wait_or_for_a_stop() {
    let checkpoint = |assembling, sealed| Some(CheckpointEvidence { assembling, sealed });
    let checkpoints = [
        (None, false),
        (checkpoint(false, false), false),
        (checkpoint(true, false), false),
        (checkpoint(true, true), false),
        (checkpoint(false, true), true),
    ];
    for bits in 0..8 {
        let (stop, for_terminal, awaiting) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        for operation in [None].into_iter().chain(SENDS.map(|(_, send)| Some(send))) {
            for (checkpoint, settled) in checkpoints {
                for age in [0, 14, 15, 899, 900] {
                    let waited = age >= 15 || operation == Some(OpenSend::Unclear);
                    let expected = if age == 900 || stop {
                        TurnQuiet::Quiet {
                            prewrite_only: false,
                        }
                    } else if waited && for_terminal && awaiting && settled {
                        TurnQuiet::Quiet {
                            prewrite_only: true,
                        }
                    } else {
                        TurnQuiet::Progressing
                    };
                    assert_eq!(
                        quiet_turn(age, stop, for_terminal, awaiting, operation, checkpoint),
                        expected
                    );
                }
            }
        }
    }
}
