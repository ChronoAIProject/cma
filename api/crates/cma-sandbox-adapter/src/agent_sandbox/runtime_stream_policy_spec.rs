verus! {

pub open spec fn runtime_stream_admission_rule(
    kind: RuntimeStreamKind, result: (RuntimeCapacityKind, RuntimeWorkloadClass),
) -> bool {
    match kind {
        RuntimeStreamKind::Request => result == (RuntimeCapacityKind::Request, RuntimeWorkloadClass::Ordinary),
        RuntimeStreamKind::Conversation | RuntimeStreamKind::Desktop => result == (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Ordinary),
        RuntimeStreamKind::ContinuityConversation => result == (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Continuity),
    }
}

pub open spec fn runtime_stream_remaining_rule(elapsed_nanos: u128, result: u64) -> bool {
    if elapsed_nanos >= 10_000_000_000 {
        result == 0
    } else {
        result + elapsed_nanos == 10_000_000_000
    }
}

pub open spec fn runtime_stream_upgrade_refusal_rule(status: u16, result: StreamUpgradeRefusal) -> bool {
    &&& (result is Capacity <==> status == 429)
    &&& (result is Rejected <==> status == 400 || status == 401 || status == 403 || status == 405 || status == 422)
    &&& (result is Unavailable <==> status != 429 && status != 400 && status != 401 && status != 403 && status != 405 && status != 422)
}

pub open spec fn runtime_stream_terminal_rule(closed: bool, failed: bool, terminal: Option<bool>, result: (bool, bool)) -> bool {
    match terminal {
        Some(true) => result == (true, false),
        Some(false) => result == (true, true),
        None => result == (closed, failed),
    }
}

pub open spec fn runtime_stream_refuses_io_rule(closed: bool, failed: bool, writing: bool, result: bool) -> bool {
    !result <==> !failed && (!closed || !writing)
}

pub open spec fn runtime_stream_eof_rule(completed: bool, before: usize, after: usize, remaining: usize, result: bool) -> bool {
    !result <==> !completed || before != after || remaining == 0
}

}
