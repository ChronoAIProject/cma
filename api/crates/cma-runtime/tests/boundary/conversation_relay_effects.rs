use cma_runtime::conversation_relay_effects::*;

#[test]
fn conversation_bridge_contract() {
    let live = conversation_bridge::<u64, u64>(Ok(Some(7)));
    let missing = conversation_bridge::<u64, u64>(Ok(None));
    let refused = conversation_bridge::<u64, u64>(Err(9));
    assert!(
        live == ConversationBridge::Relay(7u64)
            && missing == ConversationBridge::Missing
            && refused == ConversationBridge::Refuse(9u64)
    );
}

#[test]
fn conversation_attachment_key_contract() {
    let live = conversation_attachment_key(Some(7u64));
    let missing = conversation_attachment_key(None::<u64>);
    assert!(
        live == Ok(7u64) && missing == Err("operation has no confirmed attachment for this slot")
    );
}

#[test]
fn conversation_recovery_outcome_contract() {
    let used = conversation_recovery_outcome(true);
    let unavailable = conversation_recovery_outcome(false);
    assert!(
        used.is_ok()
            && unavailable
                == Err(ConversationRefusal {
                    code: "capacity_recovery_lease",
                    detail: "capacity recovery lease is missing or already consumed",
                    retryable: false
                })
    );
}

#[test]
fn conversation_delivery_outcome_contract() {
    let yes = conversation_delivery_outcome(Ok(true));
    let no = conversation_delivery_outcome(Ok(false));
    let refused = conversation_delivery_outcome(Err(()));
    assert!(
        yes == Ok(true)
            && no == Ok(false)
            && refused
                == Err(ConversationRefusal {
                    code: "output_acknowledgement_required",
                    detail: "this agent conversation requires durable output acknowledgement",
                    retryable: false
                })
    );
}

#[test]
fn conversation_frame_limit_contract() {
    let framed = conversation_frame_limit(128, 24);
    let excess = conversation_frame_limit(usize::MAX, 0);
    assert!(framed == Some(153usize) && excess.is_none());
}

#[test]
fn conversation_output_worker_contract() {
    let first = conversation_output_worker(Some(7u64), Some(8u64));
    let legacy = conversation_output_worker(None::<u64>, Some(8u64));
    let neither = conversation_output_worker::<u64, u64>(None, None);
    assert!(
        first == ConversationWorker::Reliable(7u64)
            && legacy == ConversationWorker::Legacy(8u64)
            && neither == ConversationWorker::Idle
    );
}

#[test]
fn conversation_ready_contract() {
    let acknowledged = conversation_ready::<u64, u64>(Ok(7), true);
    let legacy = conversation_ready::<u64, u64>(Ok(7), false);
    let failed = conversation_ready::<u64, u64>(Err(9), false);
    assert!(acknowledged == Ok((7u64, false)) && legacy == Ok((7u64, true)) && failed == Err(9u64));
}

#[test]
fn conversation_socket_input_contract() {
    let binary = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Binary(7))));
    let close = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Close)));
    let absent = conversation_socket_input::<u64, u64>(None);
    let text = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Text)));
    let control = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Control)));
    let error = conversation_socket_input::<u64, u64>(Some(Err(9)));
    assert!(
        binary == ConversationSocketInput::Binary(7u64)
            && close == ConversationSocketInput::Close
            && absent == ConversationSocketInput::Close
            && text == ConversationSocketInput::Text
            && control == ConversationSocketInput::Ignore
            && error == ConversationSocketInput::Failure(9u64)
    );
}

#[test]
fn conversation_ack_payload_contract() {
    let cursor = conversation_ack_payload(Some((7u64, 31u64)));
    let invalid = conversation_ack_payload(None::<(u64, u64)>);
    assert!(cursor == ConversationAck::Send((7u64, 31u64)) && invalid == ConversationAck::Close);
}

#[test]
fn conversation_ack_status_contract() {
    let accepted = conversation_ack_status(true);
    let refused = conversation_ack_status(false);
    assert!(
        accepted == ConversationAckStatus::Continue
            && refused == ConversationAckStatus::WarnAndAbort
    );
}

#[test]
fn conversation_sent_cursor_contract() {
    let delivered = conversation_sent_cursor(23, true);
    let failed = conversation_sent_cursor(23, false);
    assert!(delivered == Some(23u64) && failed.is_none());
}

#[test]
fn conversation_wait_output_contract() {
    let last = conversation_wait_output(true);
    let active = conversation_wait_output(false);
    assert!(!last && active);
}

#[test]
fn conversation_watch_output_contract() {
    let changed = conversation_watch_output::<u64>(Ok(()));
    let closed = conversation_watch_output(Err(7u64));
    assert!(changed && !closed);
}

#[test]
fn conversation_outbound_frame_contract() {
    let frame = conversation_outbound_frame(ConversationOutbound::Frame(7u64), 1, 2);
    let gap = conversation_outbound_frame::<u64>(ConversationOutbound::Gap(13), 1, 2);
    assert!(
        frame
            == ConversationFrame::Binary {
                lane: 1u8,
                bytes: 7u64
            }
            && gap
                == ConversationFrame::Gap {
                    lane: 2u8,
                    frames: 13usize
                }
    );
}

#[test]
fn conversation_bridge_origin_contract() {
    let active = conversation_bridge_origin(Some(7u64));
    let absent = conversation_bridge_origin(None::<u64>);
    assert!(
        active == ConversationBridgeOrigin::Active(7u64)
            && absent == ConversationBridgeOrigin::LookUpDormant
    );
}
