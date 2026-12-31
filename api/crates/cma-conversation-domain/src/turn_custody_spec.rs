verus! {

pub open spec fn same_turn_position(left: TurnOperation, right: TurnOperation) -> bool {
    left.turn == right.turn && left.generation == right.generation
}

pub open spec fn stale_operation_rule(
    operation: TurnOperation, dispatch: TurnOperation, sends_message: bool, settled_control: bool, blocks: bool,
) -> bool {
    let message = operation.sequence == dispatch.sequence && sends_message;
    let later_control = operation.sequence > dispatch.sequence && settled_control;
    !blocks <==> same_turn_position(operation, dispatch) && (message || later_control)
}

pub open spec fn unconfirmed_message_rule(operation: TurnOperation, dispatch: TurnOperation, unconfirmed: bool, awaiting: bool) -> bool {
    awaiting <==> unconfirmed && operation == dispatch
}

pub open spec fn confirmed_stop_rule(operation: TurnOperation, message: TurnOperation, confirmed_interrupt: bool, stops: bool) -> bool {
    stops <==> confirmed_interrupt && same_turn_position(operation, message) && operation.sequence > message.sequence
}

}
