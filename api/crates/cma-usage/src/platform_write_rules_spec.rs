verus! {

pub open spec fn platform_log_queues(log: PlatformTurnLog, sharded: bool) -> bool {
    log is Started || (!sharded && log is Terminal)
}

pub open spec fn platform_turn_queues_rule(
    logs: &[PlatformTurnLog], sharded: bool, queues: bool,
) -> bool {
    queues == (exists|index: int| 0 <= index < logs@.len()
        && platform_log_queues(#[trigger] logs@[index], sharded))
}


pub open spec fn platform_write_queues_rule(
    request: PlatformWriteRequest<'_>, sharded: bool, queues: bool,
) -> bool {
    match request {
        PlatformWriteRequest::Admission => queues,
        PlatformWriteRequest::Settlement => queues == !sharded,
        PlatformWriteRequest::Conversation(logs) => platform_turn_queues_rule(logs, sharded, queues),
    }
}

}
