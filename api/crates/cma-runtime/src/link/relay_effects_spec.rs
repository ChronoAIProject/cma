verus! {

pub open spec fn conversation_bridge_rule<T, E>(observed: Result<Option<T>, E>, step: ConversationBridge<T, E>) -> bool {
    &&& (step is Missing) <==> observed == Ok(None)
    &&& step matches ConversationBridge::Relay(bridge) ==> observed == Ok(Some(bridge))
    &&& step matches ConversationBridge::Refuse(error) ==> observed == Err(error)
}

pub open spec fn conversation_attachment_key_rule<T>(key: Option<T>, selected: Result<T, &str>) -> bool {
    &&& (selected is Err) <==> key is None
    &&& selected matches Ok(retained) ==> key == Some(retained)
    &&& selected matches Err(detail) ==> detail@ == "operation has no confirmed attachment for this slot"@
}

pub open spec fn conversation_recovery_outcome_rule(consumed: bool, next: Result<(), ConversationRefusal>) -> bool {
    &&& (next is Ok) <==> consumed
    &&& next matches Err(refusal) ==> {
        &&& refusal.code@ == "capacity_recovery_lease"@
        &&& refusal.detail@ == "capacity recovery lease is missing or already consumed"@
        &&& !refusal.retryable
    }
}

pub open spec fn conversation_delivery_outcome_rule(observed: Result<bool, ()>, next: Result<bool, ConversationRefusal>) -> bool {
    &&& (next is Err) <==> observed is Err
    &&& next matches Ok(enabled) ==> observed == Ok(enabled)
    &&& next matches Err(refusal) ==> {
        &&& refusal.code@ == "output_acknowledgement_required"@
        &&& refusal.detail@ == "this agent conversation requires durable output acknowledgement"@
        &&& !refusal.retryable
    }
}

pub open spec fn conversation_frame_limit_rule(payload: usize, identity: usize, limit: Option<usize>) -> bool {
    let total = 1 + payload as int + identity as int;
    &&& (limit is Some) <==> total <= usize::MAX
    &&& limit matches Some(selected) ==> selected as int == total
}

pub open spec fn conversation_output_worker_rule<R, L>(reliable: Option<R>, legacy: Option<L>, worker: ConversationWorker<R, L>) -> bool {
    &&& (worker is Reliable) <==> (reliable is Some)
    &&& (worker is Legacy) <==> (reliable is None && legacy is Some)
    &&& worker matches ConversationWorker::Reliable(events) ==> reliable == Some(events)
    &&& worker matches ConversationWorker::Legacy(events) ==> legacy == Some(events)
}

pub open spec fn conversation_ready_rule<T, E>(encoded: Result<T, E>, acknowledged: bool, ready: Result<(T, bool), E>) -> bool {
    &&& ready matches Ok((frame, replay)) ==> encoded == Ok(frame) && replay == !acknowledged
    &&& ready matches Err(error) ==> encoded == Err(error)
}

pub open spec fn conversation_socket_input_rule<B, E>(observed: Option<Result<ConversationMessage<B>, E>>, next: ConversationSocketInput<B, E>) -> bool {
    &&& (next is Close) <==> (observed is None || observed == Some(Ok(ConversationMessage::Close)))
    &&& (next is Text) <==> observed == Some(Ok(ConversationMessage::Text))
    &&& (next is Ignore) <==> observed == Some(Ok(ConversationMessage::Control))
    &&& next matches ConversationSocketInput::Binary(bytes) ==> observed == Some(Ok(ConversationMessage::Binary(bytes)))
    &&& next matches ConversationSocketInput::Failure(error) ==> observed == Some(Err(error))
}

pub open spec fn conversation_ack_payload_rule<T>(decoded: Option<T>, next: ConversationAck<T>) -> bool {
    &&& (next is Close) <==> decoded is None
    &&& next matches ConversationAck::Send(identity) ==> decoded == Some(identity)
}

pub open spec fn conversation_ack_status_rule(accepted: bool, next: ConversationAckStatus) -> bool {
    (next is WarnAndAbort) <==> !accepted
}

pub open spec fn conversation_sent_cursor_rule(transmitted: u64, sent: bool, retained: Option<u64>) -> bool {
    &&& (retained is None) <==> !sent
    &&& retained matches Some(cursor) ==> cursor == transmitted
}

pub open spec fn conversation_wait_output_rule(finished: bool, wait: bool) -> bool {
    !wait <==> finished
}

pub open spec fn conversation_watch_output_rule<E>(observed: Result<(), E>, active: bool) -> bool {
    !active <==> observed is Err
}

pub open spec fn conversation_outbound_frame_rule<T>(observed: ConversationOutbound<T>, data_lane: u8, gap_lane: u8, frame: ConversationFrame<T>) -> bool {
    &&& frame matches ConversationFrame::Binary { lane, bytes } ==> lane == data_lane && observed == ConversationOutbound::Frame(bytes)
    &&& frame matches ConversationFrame::Gap { lane, frames } ==> lane == gap_lane && observed == ConversationOutbound::Gap(frames)
}

pub open spec fn conversation_bridge_origin_rule<T>(observed: Option<T>, origin: ConversationBridgeOrigin<T>) -> bool {
    &&& (origin is LookUpDormant) <==> observed is None
    &&& origin matches ConversationBridgeOrigin::Active(bridge) ==> observed == Some(bridge)
}

}
