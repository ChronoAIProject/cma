use cma_runtime::conversation_relay_effects::*;

use vstd::prelude::*;

verus! {

pub fn check_bridge() {
    let live = conversation_bridge::<u64, u64>(Ok(Some(7)));
    let missing = conversation_bridge::<u64, u64>(Ok(None));
    let refused = conversation_bridge::<u64, u64>(Err(9));
    assert(live == ConversationBridge::Relay(7u64) && missing == ConversationBridge::Missing && refused == ConversationBridge::Refuse(9u64)); // checks conversation_bridge_rule as relay-bridge with conversation_relay_effects_client::check_bridge in conversation_relay_effects::conversation_bridge_contract
}

pub fn check_launch_key() {
    let live = conversation_attachment_key(Some(7u64));
    let missing = conversation_attachment_key(None::<u64>);
    assert(live == Ok(7u64) && (missing matches Err(detail) && detail@ == "operation has no confirmed attachment for this slot"@)); // checks conversation_attachment_key_rule as relay-launch-key with conversation_relay_effects_client::check_launch_key in conversation_relay_effects::conversation_attachment_key_contract
}

pub fn check_recovery() {
    let used = conversation_recovery_outcome(true);
    let unavailable = conversation_recovery_outcome(false);
    assert(used is Ok && (unavailable matches Err(refusal) && refusal.code@ == "capacity_recovery_lease"@ && refusal.detail@ == "capacity recovery lease is missing or already consumed"@ && !refusal.retryable)); // checks conversation_recovery_outcome_rule as relay-recovery with conversation_relay_effects_client::check_recovery in conversation_relay_effects::conversation_recovery_outcome_contract
}

pub fn check_delivery() {
    let yes = conversation_delivery_outcome(Ok(true));
    let no = conversation_delivery_outcome(Ok(false));
    let refused = conversation_delivery_outcome(Err(()));
    assert(yes == Ok(true) && no == Ok(false) && (refused matches Err(refusal) && refusal.code@ == "output_acknowledgement_required"@ && refusal.detail@ == "this agent conversation requires durable output acknowledgement"@ && !refusal.retryable)); // checks conversation_delivery_outcome_rule as relay-delivery with conversation_relay_effects_client::check_delivery in conversation_relay_effects::conversation_delivery_outcome_contract
}

pub fn check_limit() {
    let framed = conversation_frame_limit(128, 24);
    let excess = conversation_frame_limit(usize::MAX, 0);
    assert(framed == Some(153usize) && excess.is_none()); // checks conversation_frame_limit_rule as relay-limit with conversation_relay_effects_client::check_limit in conversation_relay_effects::conversation_frame_limit_contract
}

pub fn check_worker() {
    let first = conversation_output_worker(Some(7u64), Some(8u64));
    let legacy = conversation_output_worker(None::<u64>, Some(8u64));
    let neither = conversation_output_worker::<u64, u64>(None, None);
    assert(first == ConversationWorker::Reliable(7u64) && legacy == ConversationWorker::Legacy(8u64) && neither == ConversationWorker::Idle); // checks conversation_output_worker_rule as relay-worker with conversation_relay_effects_client::check_worker in conversation_relay_effects::conversation_output_worker_contract
}

pub fn check_ready() {
    let acknowledged = conversation_ready::<u64, u64>(Ok(7), true);
    let legacy = conversation_ready::<u64, u64>(Ok(7), false);
    let failed = conversation_ready::<u64, u64>(Err(9), false);
    assert(acknowledged == Ok((7u64, false)) && legacy == Ok((7u64, true)) && failed == Err(9u64)); // checks conversation_ready_rule as relay-ready with conversation_relay_effects_client::check_ready in conversation_relay_effects::conversation_ready_contract
}

pub fn check_socket() {
    let binary = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Binary(7))));
    let close = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Close)));
    let absent = conversation_socket_input::<u64, u64>(None);
    let text = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Text)));
    let control = conversation_socket_input::<u64, u64>(Some(Ok(ConversationMessage::Control)));
    let error = conversation_socket_input::<u64, u64>(Some(Err(9)));
    assert(binary == ConversationSocketInput::Binary(7u64) && close == ConversationSocketInput::Close && absent == ConversationSocketInput::Close && text == ConversationSocketInput::Text && control == ConversationSocketInput::Ignore && error == ConversationSocketInput::Failure(9u64)); // checks conversation_socket_input_rule as relay-socket with conversation_relay_effects_client::check_socket in conversation_relay_effects::conversation_socket_input_contract
}

pub fn check_ack_payload() {
    let cursor = conversation_ack_payload(Some((7u64, 31u64)));
    let invalid = conversation_ack_payload(None::<(u64, u64)>);
    assert(cursor == ConversationAck::Send((7u64, 31u64)) && invalid == ConversationAck::Close); // checks conversation_ack_payload_rule as relay-ack-payload with conversation_relay_effects_client::check_ack_payload in conversation_relay_effects::conversation_ack_payload_contract
}

pub fn check_ack_status() {
    let accepted = conversation_ack_status(true);
    let refused = conversation_ack_status(false);
    assert(accepted == ConversationAckStatus::Continue && refused == ConversationAckStatus::WarnAndAbort); // checks conversation_ack_status_rule as relay-ack-status with conversation_relay_effects_client::check_ack_status in conversation_relay_effects::conversation_ack_status_contract
}

pub fn check_cursor() {
    let delivered = conversation_sent_cursor(23, true);
    let failed = conversation_sent_cursor(23, false);
    assert(delivered == Some(23u64) && failed.is_none()); // checks conversation_sent_cursor_rule as relay-cursor with conversation_relay_effects_client::check_cursor in conversation_relay_effects::conversation_sent_cursor_contract
}

pub fn check_wait() {
    let last = conversation_wait_output(true);
    let active = conversation_wait_output(false);
    assert(!last && active); // checks conversation_wait_output_rule as relay-wait with conversation_relay_effects_client::check_wait in conversation_relay_effects::conversation_wait_output_contract
}

pub fn check_watch() {
    let changed = conversation_watch_output::<u64>(Ok(()));
    let closed = conversation_watch_output(Err(7u64));
    assert(changed && !closed); // checks conversation_watch_output_rule as relay-watch with conversation_relay_effects_client::check_watch in conversation_relay_effects::conversation_watch_output_contract
}

pub fn check_frame() {
    let frame = conversation_outbound_frame(ConversationOutbound::Frame(7u64), 1, 2);
    let gap = conversation_outbound_frame::<u64>(ConversationOutbound::Gap(13), 1, 2);
    assert(frame == ConversationFrame::Binary { lane: 1u8, bytes: 7u64 } && gap == ConversationFrame::Gap { lane: 2u8, frames: 13usize }); // checks conversation_outbound_frame_rule as relay-frame with conversation_relay_effects_client::check_frame in conversation_relay_effects::conversation_outbound_frame_contract
}

pub fn check_origin() {
    let active = conversation_bridge_origin(Some(7u64));
    let absent = conversation_bridge_origin(None::<u64>);
    assert(active == ConversationBridgeOrigin::Active(7u64) && absent == ConversationBridgeOrigin::LookUpDormant); // checks conversation_bridge_origin_rule as relay-origin with conversation_relay_effects_client::check_origin in conversation_relay_effects::conversation_bridge_origin_contract
}

}
