verus! {

pub open spec fn message_ended(state: Option<FirstMessageDelivery>) -> bool {
    state is None || state->0 is Completed || state->0 is Failed
}

pub open spec fn restart_admitted(agent: StoppedAgent<'_>, requested_at: Option<u64>) -> bool {
    &&& agent.status is Stopped && agent.stop is Some && *agent.stop->0 is Owner && agent.requested_stop is None
    &&& agent.stopped_at is Some && agent.updated_at is Some && requested_at is Some
    &&& agent.stopped_at->0 <= agent.updated_at->0 <= requested_at->0
    &&& agent.was_ready && !agent.deleted && !agent.failed && agent.settled && agent.queued == 0
    &&& message_ended(agent.first_message)
    &&& agent.operation is None || !(agent.operation->0 is DispatchFenced || agent.operation->0 is RecoveryRequired)
    &&& agent.revision < u64::MAX && (agent.active_turn is None || agent.last_sequence < u64::MAX)
}

pub open spec fn owner_restart_rule(
    agent: StoppedAgent<'_>, requested_at: Option<u64>, plan: Option<RestartPlan>,
) -> bool {
    &&& plan is Some <==> restart_admitted(agent, requested_at)
    &&& plan is Some ==> plan->0.revision == agent.revision + 1
        && plan->0.last_sequence == agent.last_sequence + if agent.active_turn is Some { 1int } else { 0int }
        && plan->0.interrupted == (agent.active_turn is Some)
}

pub open spec fn next_sequence_rule(last: u64, next: Option<u64>) -> bool {
    if last < u64::MAX { next is Some && next->0 == last + 1 } else { next is None }
}

pub open spec fn open_message_turn_rule(
    status: AgentStatus, stop: Option<&AgentStopReason>, first_message: Option<FirstMessageDelivery>, turn: Option<u64>,
    last_sequence: u64, active_turn: Option<u64>, open: Option<u64>,
) -> bool {
    let left = {
        &&& status is Stopped && stop is Some && *stop->0 is Owner
        &&& !message_ended(first_message) && turn is Some && 0 < turn->0 <= last_sequence
        &&& active_turn is None || active_turn->0 == turn->0
    };
    if left { open == turn } else { open is None }
}

pub open spec fn closed_turn_rule(active_turn: Option<u64>, result: Result<(), SandboxModelError>) -> bool {
    result == if active_turn is None {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.restart" })
    }
}

pub open spec fn named_turn_rule(open: Option<u64>, turn: u64, result: Result<(), SandboxModelError>) -> bool {
    result == if open == Some(turn) {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.restart.first_message" })
    }
}

} // verus!
