verus! {

pub open spec fn dispatch_turn_rule(
    expected: DispatchMark, active: Option<u64>, generation: Option<u64>, same_conversation: bool, current: bool,
) -> bool {
    current <==> same_conversation && active is Some && active->Some_0 == expected.turn && generation is Some
        && generation->Some_0 == expected.generation
}

pub open spec fn fenced_operation_rule(
    expected: DispatchMark, operation: Option<DispatchMark>, fenced: bool, held: bool,
) -> bool {
    held <==> fenced && operation == Some(expected)
}

pub open spec fn dispatch_open_rule(
    live: bool, stopping: bool, parent_active: bool, capturing: bool, open: bool,
) -> bool {
    open <==> live && parent_active && !(stopping || capturing)
}

pub open spec fn first_dispatch_rule(expected: DispatchMark, first: Option<(u64, Option<u64>)>, held: bool) -> bool {
    held <==> first == Some((expected.operation, Some(expected.turn)))
}

pub open spec fn steering_binding_rule(record: SteeringRecord, operation: u64, valid: bool) -> bool {
    let fenced = record.operation == operation && record.turn < operation && record.target == Some(record.turn);
    valid <==> fenced && record.own_command && record.same_time && !(record.response || record.older_than_agent)
}

pub open spec fn message_order_rule(control: u64, message: u64, follows: Option<bool>) -> bool {
    match follows {
        Some(next) => control < u64::MAX && (next <==> message == control + 1),
        None => control == u64::MAX,
    }
}

pub open spec fn interrupting_message_rule(
    interrupts: bool, response: bool, same_request: bool, after: Option<u64>, target: u64, valid: bool,
) -> bool {
    valid <==> after is Some && after->Some_0 == target && interrupts && response && same_request
}

pub open spec fn unpublished_open_rule(
    generation: Option<u64>, was_ready: bool, busy: bool, stage: OpeningStage, other_lease: bool, open: bool,
) -> bool {
    open <==> generation == Some(1u64) && !(was_ready || busy) && !(stage is Other)
        && (stage is Starting ==> !other_lease)
}

pub open spec fn expiring_command_rule(
    target: DispatchMark, dispatch: DispatchMark, same_command: bool, message: bool, finished: bool, ends: bool,
) -> bool {
    ends <==> dispatch == target && same_command && message && !finished
}

pub open spec fn expiring_checkpoint_rule(held: u64, target: u64, empty: bool, current: bool, settles: bool) -> bool {
    !settles <==> held > target || (!empty && !current)
}

}
