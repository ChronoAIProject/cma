verus! {

pub open spec fn delivery_state_rule(delivery: AgentOperationDelivery, state: SendState) -> bool {
    &&& (state is Fenced) == (delivery is DispatchFenced)
    &&& (state is Unclear) == (delivery is RecoveryRequired)
    &&& (state is Received) == (delivery is WriteConfirmed || delivery is ExecutionObserved)
}

pub open spec fn confirmed(delivery: AgentOperationDelivery) -> bool {
    delivery is WriteConfirmed || delivery is ExecutionObserved
}

pub open spec fn recorded(command: CommandSend) -> AgentOperationDelivery {
    match command.observed {
        Some(observed) => observed,
        None => command.dispatched,
    }
}

/// The operation carries this very message.
pub open spec fn same_send(command: CommandSend, operation: Option<OperationSend>) -> bool {
    operation is Some && operation->0.kind@ == "send_message"@ && operation->0.sequence
        == command.sequence
}

pub open spec fn still_fenced(command: CommandSend, operation: Option<OperationSend>) -> bool {
    recorded(command) is DispatchFenced && same_send(command, operation)
        && operation->0.delivery is DispatchFenced
}

pub open spec fn now_unclear(command: CommandSend, operation: Option<OperationSend>) -> bool {
    (recorded(command) is DispatchFenced || recorded(command) is RecoveryRequired)
        && same_send(command, operation) && operation->0.delivery is RecoveryRequired
}

pub open spec fn received(command: CommandSend, operation: Option<OperationSend>) -> bool {
    confirmed(recorded(command)) || ((recorded(command) is DispatchFenced
        || recorded(command) is RecoveryRequired) && same_send(command, operation) && confirmed(
        operation->0.delivery,
    ))
}

pub open spec fn joined_state_rule(
    command: CommandSend,
    operation: Option<OperationSend>,
    state: SendState,
) -> bool {
    &&& (state is Received) == received(command, operation)
    &&& (state is Fenced) == still_fenced(command, operation)
    &&& (state is Unclear) == now_unclear(command, operation)
}

pub open spec fn may_ask(command: CommandSend, operation: Option<OperationSend>) -> bool {
    &&& command.dispatched is DispatchFenced
    &&& still_fenced(command, operation) || now_unclear(command, operation)
    &&& operation->0.turn == command.turn
    &&& operation->0.generation == command.generation
}

pub open spec fn asks_runtime_rule(
    command: CommandSend,
    operation: Option<OperationSend>,
    asks: bool,
) -> bool {
    asks == may_ask(command, operation)
}

/// Both records of this send say that its writer ended without a result.
pub open spec fn writer_ended(command: CommandSend, operation: Option<OperationSend>) -> bool {
    command.observed == Some(AgentOperationDelivery::RecoveryRequired) && same_send(
        command,
        operation,
    ) && operation->0.delivery is RecoveryRequired
}

pub open spec fn asks_now_rule(
    command: CommandSend,
    operation: Option<OperationSend>,
    claimed_until: Option<u64>,
    now: u64,
    asks: bool,
) -> bool {
    let claimed = claimed_until is Some && now < claimed_until->0;
    asks == (may_ask(command, operation) && (!claimed || writer_ended(command, operation)))
}

pub open spec fn settled_end_rule(
    command: CommandSend,
    operation: Option<OperationSend>,
    seal: SealCheck,
    end: SendEnd,
) -> bool {
    let unread = seal.unwritten && !seal.interrupted && !seal.partial && may_ask(
        command,
        operation,
    );
    let settles = still_fenced(command, operation) || now_unclear(command, operation) || received(
        command,
        operation,
    );
    &&& (end is NotReceived) == unread
    &&& (end is Stopped) == (!unread && seal.stopped && settles)
}

pub open spec fn awaits_proof_rule(state: SendState, waits: bool) -> bool {
    waits == !(state is Received || state is Closed)
}

pub open spec fn send_end_rule(state: SendState, proof: RuntimeProof, end: SendEnd) -> bool {
    let unconfirmed = state is Fenced || state is Unclear;
    &&& (end is NotReceived) == (proof is NeverReceived && unconfirmed)
    &&& (end is Stopped) == (proof is Stopped && !(state is Closed))
    &&& (proof is Missing ==> end is Open)
}

pub open spec fn turn_check_rule(
    runtime: bool,
    automatic_stops: bool,
    requested_stop: bool,
    state: SendState,
    check: TurnCheck,
) -> bool {
    let may_stop = automatic_stops || requested_stop;
    &&& (check is Stop) == (runtime && may_stop)
    &&& (check is Ask) == (runtime && !may_stop && (state is Fenced || state is Unclear))
}

pub open spec fn seal_settles_rule(end: SendEnd, output: SealedOutputCheck, settles: bool) -> bool {
    settles == (!(end is Open) && output.agrees && (output.partial ==> output.through)
        && output.dated)
}

pub open spec fn keeps_prompt_rule(
    end: SendEnd,
    command: CommandSend,
    operation: Option<OperationSend>,
    keeps: bool,
) -> bool {
    keeps == (end is Stopped && operation is Some && operation->0.sequence == command.sequence && (
    operation->0.delivery is DispatchFenced || operation->0.delivery is RecoveryRequired))
}

} // verus!
