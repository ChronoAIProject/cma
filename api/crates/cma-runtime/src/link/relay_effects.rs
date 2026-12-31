//! Effect choices at the runtime conversation transport boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_effects_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationBridge<T, E> {
    Relay(T),
    Missing,
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures conversation_bridge_rule(observed, step)))]
pub fn conversation_bridge<T, E>(observed: Result<Option<T>, E>) -> ConversationBridge<T, E> {
    match observed {
        Ok(Some(bridge)) => ConversationBridge::Relay(bridge),
        Ok(None) => ConversationBridge::Missing,
        Err(error) => ConversationBridge::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures conversation_attachment_key_rule(key, selected)))]
pub fn conversation_attachment_key<T>(key: Option<T>) -> Result<T, &'static str> {
    match key {
        Some(key) => Ok(key),
        None => Err("operation has no confirmed attachment for this slot"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationRefusal {
    pub code: &'static str,
    pub detail: &'static str,
    pub retryable: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_recovery_outcome_rule(consumed, next)))]
pub fn conversation_recovery_outcome(consumed: bool) -> Result<(), ConversationRefusal> {
    if consumed {
        Ok(())
    } else {
        Err(ConversationRefusal {
            code: "capacity_recovery_lease",
            detail: "capacity recovery lease is missing or already consumed",
            retryable: false,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_delivery_outcome_rule(observed, next)))]
pub fn conversation_delivery_outcome(
    observed: Result<bool, ()>,
) -> Result<bool, ConversationRefusal> {
    match observed {
        Ok(enabled) => Ok(enabled),
        Err(()) => Err(ConversationRefusal {
            code: "output_acknowledgement_required",
            detail: "this agent conversation requires durable output acknowledgement",
            retryable: false,
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures conversation_frame_limit_rule(payload, identity, limit)))]
pub fn conversation_frame_limit(payload: usize, identity: usize) -> Option<usize> {
    match payload.checked_add(1) {
        Some(framed) => framed.checked_add(identity),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationWorker<R, L> {
    Reliable(R),
    Legacy(L),
    Idle,
}

#[cfg_attr(verus_keep_ghost, verus_spec(worker => ensures conversation_output_worker_rule(reliable, legacy, worker)))]
pub fn conversation_output_worker<R, L>(
    reliable: Option<R>,
    legacy: Option<L>,
) -> ConversationWorker<R, L> {
    match (reliable, legacy) {
        (Some(events), _) => ConversationWorker::Reliable(events),
        (None, Some(events)) => ConversationWorker::Legacy(events),
        (None, None) => ConversationWorker::Idle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures conversation_ready_rule(encoded, acknowledged, ready)))]
pub fn conversation_ready<T, E>(encoded: Result<T, E>, acknowledged: bool) -> Result<(T, bool), E> {
    match encoded {
        Ok(frame) => Ok((frame, !acknowledged)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationSocketInput<B, E> {
    Binary(B),
    Close,
    Text,
    Ignore,
    Failure(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationMessage<B> {
    Binary(B),
    Close,
    Text,
    Control,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_socket_input_rule(observed, next)))]
pub fn conversation_socket_input<B, E>(
    observed: Option<Result<ConversationMessage<B>, E>>,
) -> ConversationSocketInput<B, E> {
    match observed {
        Some(Ok(ConversationMessage::Binary(bytes))) => ConversationSocketInput::Binary(bytes),
        None | Some(Ok(ConversationMessage::Close)) => ConversationSocketInput::Close,
        Some(Ok(ConversationMessage::Text)) => ConversationSocketInput::Text,
        Some(Ok(ConversationMessage::Control)) => ConversationSocketInput::Ignore,
        Some(Err(error)) => ConversationSocketInput::Failure(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationAck<T> {
    Send(T),
    Close,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_ack_payload_rule(decoded, next)))]
pub fn conversation_ack_payload<T>(decoded: Option<T>) -> ConversationAck<T> {
    match decoded {
        Some(identity) => ConversationAck::Send(identity),
        None => ConversationAck::Close,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationAckStatus {
    Continue,
    WarnAndAbort,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures conversation_ack_status_rule(accepted, next)))]
pub fn conversation_ack_status(accepted: bool) -> ConversationAckStatus {
    if accepted {
        ConversationAckStatus::Continue
    } else {
        ConversationAckStatus::WarnAndAbort
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures conversation_sent_cursor_rule(transmitted, sent, retained)))]
pub fn conversation_sent_cursor(transmitted: u64, sent: bool) -> Option<u64> {
    if sent {
        Some(transmitted)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures conversation_wait_output_rule(finished, wait)))]
pub fn conversation_wait_output(finished: bool) -> bool {
    !finished
}

#[cfg_attr(verus_keep_ghost, verus_spec(active => ensures conversation_watch_output_rule(observed, active)))]
pub fn conversation_watch_output<E>(observed: Result<(), E>) -> bool {
    observed.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationOutbound<T> {
    Frame(T),
    Gap(usize),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationFrame<T> {
    Binary { lane: u8, bytes: T },
    Gap { lane: u8, frames: usize },
}

#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures conversation_outbound_frame_rule(observed, data_lane, gap_lane, frame)))]
pub fn conversation_outbound_frame<T>(
    observed: ConversationOutbound<T>,
    data_lane: u8,
    gap_lane: u8,
) -> ConversationFrame<T> {
    match observed {
        ConversationOutbound::Frame(bytes) => ConversationFrame::Binary {
            lane: data_lane,
            bytes,
        },
        ConversationOutbound::Gap(frames) => ConversationFrame::Gap {
            lane: gap_lane,
            frames,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationBridgeOrigin<T> {
    Active(T),
    LookUpDormant,
}

#[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures conversation_bridge_origin_rule(observed, origin)))]
pub fn conversation_bridge_origin<T>(observed: Option<T>) -> ConversationBridgeOrigin<T> {
    match observed {
        Some(bridge) => ConversationBridgeOrigin::Active(bridge),
        None => ConversationBridgeOrigin::LookUpDormant,
    }
}
