verus! {

pub open spec fn conversation_owner_header_rule<T>(first: Option<T>, repeated: bool, selected: Result<Option<T>, ()>) -> bool {
    if first is Some && repeated {
        selected == Result::<Option<T>, ()>::Err(())
    } else {
        selected == Result::<Option<T>, ()>::Ok(first)
    }
}

pub open spec fn conversation_output_ack_rule(value: Option<&str>, requested: bool) -> bool {
    requested <==> (value matches Some(text) && text@ == "1"@)
}

pub open spec fn optional_coordinates(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn dormant_conversation_rule(
    query: ConversationAttachment<'_>, retained: DormantConversation<'_>, owner_agent: Option<&str>, allowed: bool,
) -> bool {
    let original_coordinates =
        (Some(retained.boot@), Some(retained.operation@), Some(retained.conversation@), Some(retained.agent@));
    let requested = (
        optional_coordinates(query.boot),
        optional_coordinates(query.operation),
        optional_coordinates(query.conversation),
        optional_coordinates(owner_agent),
    );
    allowed <==> requested == original_coordinates && !query.has_stream
        && query.challenge is None && conversation_output_ack_rule(query.output_ack, true)
}

pub open spec fn conversation_entry_rule<C>(
    coordinates: (Option<&str>, Option<&str>, Option<C>), expected_boot: &str,
    output_ack: Option<&str>, has_challenge: bool, has_stream: bool, retained_home: bool, entry: ConversationEntry<'_, C>,
) -> bool {
    let (boot, operation, conversation) = coordinates;
    let requested = conversation_output_ack_rule(output_ack, true);
    let same_boot = boot matches Some(value) && value@ == expected_boot@;
    &&& (entry is Reattach) <==> same_boot && operation is Some && conversation is Some && requested && !has_challenge
    &&& entry matches ConversationEntry::Reattach { operation: op, conversation: id }
        ==> operation is Some && op@ == operation->Some_0@ && conversation == Some(id)
    &&& (entry is WithoutAttachment) <==> boot is None && operation is None && conversation is None
        && !has_stream && (!retained_home || (requested && has_challenge))
}

pub open spec fn conversation_stream_anchor_rule(has_stream: bool, acknowledged: u64, allowed: bool) -> bool {
    !allowed <==> (acknowledged > 0 && !has_stream)
}

pub open spec fn conversation_initial_cursor_rule(acknowledged: Option<u64>, cursor: u64) -> bool {
    &&& acknowledged is None ==> cursor == 0
    &&& acknowledged matches Some(original) ==> cursor == original
}

pub open spec fn conversation_input_lane_rule(
    lane: u8, acknowledge: bool, acknowledgement_lane: u8, conversation_lane: u8, input: ConversationInput,
) -> bool {
    let acknowledgement = acknowledge && lane == acknowledgement_lane;
    &&& (input is Acknowledge) <==> acknowledgement
    &&& (input is Agent) <==> !acknowledgement && lane == conversation_lane
    &&& input matches ConversationInput::Unsupported(value) ==> value == lane
}

pub open spec fn conversation_gap_count_rule(skipped: u64, frames: usize) -> bool {
    frames as int == if skipped as int <= usize::MAX as int { skipped as int } else { usize::MAX as int }
}

pub open spec fn conversation_output_mode_rule(acknowledge: bool, mode: ConversationOutputMode) -> bool {
    (mode is Acknowledged) <==> acknowledge
}

pub open spec fn conversation_send_mode_rule(has_owner: bool, mode: ConversationSendMode) -> bool {
    (mode is Direct) <==> !has_owner
}

}

verus! {

pub open spec fn conversation_reattachment_rule<T, E>(
    observed: Result<(T, u64), E>, stream: bool, reattachment: ConversationReattachment<T, E>,
) -> bool {
    &&& (reattachment is Refuse) <==> (observed is Err)
    &&& (reattachment is StreamRequired) <==> (observed matches Ok((_, cursor)) && cursor > 0 && !stream)
    &&& reattachment matches ConversationReattachment::Attach(selected)
        ==> (observed matches Ok((original, _)) && selected == original)
    &&& reattachment matches ConversationReattachment::Refuse(reason)
        ==> (observed matches Err(original) && reason == original)
}

pub open spec fn conversation_snapshot_rule<T>(observed: Result<T, usize>, plan: ConversationSnapshot<T>) -> bool {
    &&& plan matches ConversationSnapshot::Replay(data) ==> (observed matches Ok(original) && data == original)
    &&& plan matches ConversationSnapshot::SendGapAndClose(frames) ==> (observed matches Err(skipped) && frames == skipped)
}

pub open spec fn conversation_broadcast_rule<T>(
    observed: ConversationBroadcast<T>, plan: ConversationBroadcastStep<T>,
) -> bool {
    &&& (plan is Close) <==> (observed is Closed)
    &&& plan matches ConversationBroadcastStep::Send(value)
        ==> (observed matches ConversationBroadcast::Received(original) && value == original)
    &&& plan matches ConversationBroadcastStep::SendGap(frames)
        ==> (observed matches ConversationBroadcast::Lagged(skipped) && conversation_gap_count_rule(skipped, frames))
}

pub open spec fn conversation_send_deadline_rule(
    remaining: Option<Option<u128>>, maximum: u128, deadline: ConversationDeadline,
) -> bool {
    (deadline is SendLimit) <==> (remaining is None || (remaining matches Some(Some(nanos)) && nanos >= maximum))
}

pub open spec fn conversation_send_completed_rule(result: Result<Result<(), ()>, ()>, sent: bool) -> bool {
    sent <==> (result matches Ok(outcome) && outcome is Ok)
}

}
