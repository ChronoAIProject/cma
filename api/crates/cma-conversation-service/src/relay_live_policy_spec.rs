verus! {

pub open spec fn live_read_scope_rule(requested: &str, admitted: Option<&str>, scope: LiveReadScope) -> bool {
    match scope {
        LiveReadScope::AcquireObserver => admitted is None,
        LiveReadScope::CheckObservation => admitted matches Some(agent) && agent@ == requested@,
        LiveReadScope::Refuse => admitted matches Some(agent) && agent@ != requested@,
    }
}

pub open spec fn live_observation_scope_rule(requested: &str, observed: Option<&str>, allowed: bool) -> bool {
    allowed <==> (observed matches Some(agent) && agent@ == requested@)
}

pub open spec fn live_peer_reply_rule(status: u16, reply: LivePeerReply) -> bool {
    match reply {
        LivePeerReply::Accepted => 200 <= status < 300,
        LivePeerReply::Capacity => status == 429,
        LivePeerReply::Unavailable => (status < 200 || 300 <= status) && status != 429,
    }
}

pub open spec fn live_control_query_rule(query: Option<&str>, enabled: bool) -> bool {
    enabled <==> (query matches Some(text) && text@ == "live_control=1"@)
}

pub open spec fn live_fragment_allowed_rule(
    fragment_agent: &str, owner_agent: &str, delta_bytes: usize, accepted: bool,
) -> bool {
    accepted <==> fragment_agent@ == owner_agent@ && delta_bytes <= 16384
}


pub open spec fn live_frame_room_rule(bytes: usize, limit: usize, room: bool) -> bool {
    room <==> bytes < limit
}

pub open spec fn live_retirement_shape_rule(
    fragment: bool, head_changed: bool, offset: usize, chunk_len: usize, valid: bool,
) -> bool {
    valid <==> !fragment && !head_changed && (offset as int) + 1 == chunk_len as int
}

pub open spec fn live_lag_shape_rule(fragment: bool, head_changed: bool, skipped: u64, valid: bool) -> bool {
    valid <==> skipped > 0 && !fragment && !head_changed
}


pub open spec fn live_peer_chunk_rule<T, TransportError, TimeoutError>(
    observed: &Result<Option<Result<T, TransportError>>, TimeoutError>,
    buffered: bool,
    next: &LivePeerChunk<T>,
) -> bool {
    match next {
        LivePeerChunk::Data(retained) => observed matches Ok(Some(Ok(original))) && retained == original,
        LivePeerChunk::End => !buffered && observed matches Ok(None),
        LivePeerChunk::PartialFrame => buffered && observed matches Ok(None),
        LivePeerChunk::Transport => observed matches Ok(Some(Err(_))),
        LivePeerChunk::Timeout => observed is Err,
    }
}


pub open spec fn live_owner_is_local_rule(owner: &str, local: &str, local_route: bool) -> bool {
    local_route <==> owner@ == local@
}

pub open spec fn live_retirement_exit_rule(empty: bool, exit: LiveExit) -> bool {
    match exit {
        LiveExit::CleanRetirement => empty,
        LiveExit::BufferedRetirement => !empty,
        _ => false,
    }
}

pub open spec fn live_follow_interrupt_rule(exit: LiveExit, interrupt: bool) -> bool {
    interrupt <==> exit is CleanRetirement
}

pub open spec fn live_retirement_notice_rule(enabled: bool, exit: LiveExit, notice: bool) -> bool {
    notice <==> enabled && exit is CleanRetirement
}

pub open spec fn live_admission_reply_rule<Sender, Reply>(
    sender: &Option<Sender>, reply: &Reply, delivery: &Option<(Sender, Reply)>,
) -> bool {
    match delivery {
        Some((selected, answer)) => sender matches Some(original) && selected == original && answer == reply,
        None => sender is None,
    }
}

pub open spec fn live_local_delivery_rule<T>(
    observation: &LiveLaneObservation<T>, controls: bool, action: &LiveLaneAction<T>,
) -> bool {
    match action {
        LiveLaneAction::Publish(delivered) =>
            observation matches LiveLaneObservation::Current(fragment) && delivered == fragment,
        LiveLaneAction::Gap => controls && observation is Stale,
        LiveLaneAction::Lagged(delivered) =>
            controls && (observation matches LiveLaneObservation::Lagged(original) && delivered == original),
        LiveLaneAction::Stop =>
            observation is Closed || (!controls && (observation is Stale || observation is Lagged)),
    }
}

pub open spec fn live_renewal_deadline_rule<T>(
    deadline: &Option<T>, ready: bool, renewal: &Option<T>,
) -> bool {
    match renewal {
        Some(selected) => ready && (deadline matches Some(observed) && selected == observed),
        None => !ready || deadline is None,
    }
}

pub open spec fn live_frame_delimiter_rule(byte: u8, ends: bool) -> bool {
    ends <==> byte == 10
}

pub open spec fn live_peer_open_rule<T, TransportError, TimeoutError>(
    observed: &Result<Result<T, TransportError>, TimeoutError>, open: &LivePeerOpen<T>,
) -> bool {
    match open {
        LivePeerOpen::Response(received) => observed matches Ok(Ok(original)) && received == original,
        LivePeerOpen::Transport => observed matches Ok(Err(_)),
        LivePeerOpen::Timeout => observed is Err,
    }
}

}
