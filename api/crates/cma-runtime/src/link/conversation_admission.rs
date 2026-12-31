//! Admission and identity rules for the supervisor's conversation connection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conversation_admission_spec.rs");

#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures conversation_owner_header_rule(first, repeated, selected)))]
pub fn conversation_owner_header<T>(first: Option<T>, repeated: bool) -> Result<Option<T>, ()> {
    match first {
        None => Ok(None),
        Some(_) if repeated => Err(()),
        Some(value) => Ok(Some(value)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(requested => ensures conversation_output_ack_rule(value, requested)))]
pub fn conversation_requests_ack(value: Option<&str>) -> bool {
    match value {
        Some(value) => value == "1",
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConversationAttachment<'a> {
    pub output_ack: Option<&'a str>,
    pub challenge: Option<&'a str>,
    pub boot: Option<&'a str>,
    pub operation: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub has_stream: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DormantConversation<'a> {
    pub boot: &'a str,
    pub operation: &'a str,
    pub conversation: &'a str,
    pub agent: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures dormant_conversation_rule(query, retained, owner_agent, allowed)))]
pub fn dormant_conversation_matches(
    query: ConversationAttachment<'_>,
    retained: DormantConversation<'_>,
    owner_agent: Option<&str>,
) -> bool {
    conversation_requests_ack(query.output_ack)
        && query.challenge.is_none()
        && !query.has_stream
        && match (query.boot, query.operation, query.conversation, owner_agent) {
            (Some(boot), Some(operation), Some(conversation), Some(agent)) => {
                boot == retained.boot
                    && operation == retained.operation
                    && conversation == retained.conversation
                    && agent == retained.agent
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationEntry<'a, C> {
    Reattach { operation: &'a str, conversation: C },
    WithoutAttachment,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures conversation_entry_rule(
    coordinates, expected_boot, output_ack, has_challenge, has_stream, retained_home, entry,
)))]
pub fn conversation_entry<'a, C>(
    coordinates: (Option<&str>, Option<&'a str>, Option<C>),
    expected_boot: &str,
    output_ack: Option<&str>,
    has_challenge: bool,
    has_stream: bool,
    retained_home: bool,
) -> ConversationEntry<'a, C> {
    match coordinates {
        (Some(boot), Some(operation), Some(conversation))
            if boot == expected_boot && conversation_requests_ack(output_ack) && !has_challenge =>
        {
            ConversationEntry::Reattach {
                operation,
                conversation,
            }
        }
        (None, None, None)
            if !has_stream
                && (has_challenge && conversation_requests_ack(output_ack) || !retained_home) =>
        {
            ConversationEntry::WithoutAttachment
        }
        _ => ConversationEntry::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures conversation_stream_anchor_rule(has_stream, acknowledged, allowed)))]
pub fn conversation_stream_anchor(has_stream: bool, acknowledged: u64) -> bool {
    has_stream || acknowledged == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(cursor => ensures conversation_initial_cursor_rule(acknowledged, cursor)))]
pub fn conversation_initial_cursor(acknowledged: Option<u64>) -> u64 {
    match acknowledged {
        Some(cursor) => cursor,
        None => 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationInput {
    Acknowledge,
    Agent,
    Unsupported(u8),
}

#[cfg_attr(verus_keep_ghost, verus_spec(input => ensures conversation_input_lane_rule(
    lane, acknowledge, acknowledgement_lane, conversation_lane, input,
)))]
pub fn conversation_input_lane(
    lane: u8,
    acknowledge: bool,
    acknowledgement_lane: u8,
    conversation_lane: u8,
) -> ConversationInput {
    if lane == acknowledgement_lane && acknowledge {
        ConversationInput::Acknowledge
    } else if lane == conversation_lane {
        ConversationInput::Agent
    } else {
        ConversationInput::Unsupported(lane)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(frames => ensures conversation_gap_count_rule(skipped, frames)))]
pub fn conversation_gap_count(skipped: u64) -> usize {
    if skipped as u128 > usize::MAX as u128 {
        usize::MAX
    } else {
        skipped as usize
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationOutputMode {
    Legacy,
    Acknowledged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures conversation_output_mode_rule(acknowledge, mode)))]
pub fn conversation_output_mode(acknowledge: bool) -> ConversationOutputMode {
    if acknowledge {
        ConversationOutputMode::Acknowledged
    } else {
        ConversationOutputMode::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationSendMode {
    Direct,
    Bounded,
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures conversation_send_mode_rule(has_owner, mode)))]
pub fn conversation_send_mode(has_owner: bool) -> ConversationSendMode {
    if has_owner {
        ConversationSendMode::Bounded
    } else {
        ConversationSendMode::Direct
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationReattachment<T, E> {
    Attach(T),
    StreamRequired,
    Refuse(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(reattachment => ensures conversation_reattachment_rule(observed, stream, reattachment)))]
pub fn conversation_reattachment<T, E>(
    observed: Result<(T, u64), E>,
    stream: bool,
) -> ConversationReattachment<T, E> {
    match observed {
        Ok((evidence, cursor)) if conversation_stream_anchor(stream, cursor) => {
            ConversationReattachment::Attach(evidence)
        }
        Ok(_) => ConversationReattachment::StreamRequired,
        Err(error) => ConversationReattachment::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationSnapshot<T> {
    Replay(T),
    SendGapAndClose(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures conversation_snapshot_rule(observed, plan)))]
pub fn conversation_snapshot<T>(observed: Result<T, usize>) -> ConversationSnapshot<T> {
    match observed {
        Ok(snapshot) => ConversationSnapshot::Replay(snapshot),
        Err(frames) => ConversationSnapshot::SendGapAndClose(frames),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConversationBroadcast<T> {
    Received(T),
    Lagged(u64),
    Closed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationBroadcastStep<T> {
    Send(T),
    SendGap(usize),
    Close,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures conversation_broadcast_rule(observed, plan)))]
pub fn conversation_broadcast<T>(
    observed: ConversationBroadcast<T>,
) -> ConversationBroadcastStep<T> {
    match observed {
        ConversationBroadcast::Received(value) => ConversationBroadcastStep::Send(value),
        ConversationBroadcast::Lagged(skipped) => {
            ConversationBroadcastStep::SendGap(conversation_gap_count(skipped))
        }
        ConversationBroadcast::Closed => ConversationBroadcastStep::Close,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConversationDeadline {
    Owner,
    SendLimit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures conversation_send_deadline_rule(remaining, maximum, deadline)))]
pub fn conversation_send_deadline(
    remaining: Option<Option<u128>>,
    maximum: u128,
) -> ConversationDeadline {
    match remaining {
        Some(None) => ConversationDeadline::Owner,
        Some(Some(nanos)) if nanos < maximum => ConversationDeadline::Owner,
        _ => ConversationDeadline::SendLimit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(sent => ensures conversation_send_completed_rule(result, sent)))]
pub fn conversation_send_completed(result: Result<Result<(), ()>, ()>) -> bool {
    matches!(result, Ok(Ok(())))
}
