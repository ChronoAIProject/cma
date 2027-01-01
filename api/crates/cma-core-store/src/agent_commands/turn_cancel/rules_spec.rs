verus! {
    pub open spec fn cancel_presence_rule(receipt: bool, outcome: bool, recheck: bool, result: CancelPresence) -> bool {
        result == if receipt {
            CancelPresence::Read
        } else if outcome || recheck {
            CancelPresence::Corrupt
        } else {
            CancelPresence::Without
        }
    }

    pub open spec fn cancel_receipt_rule(receipt: CancelReceipt<'_>, stop: StopCommand<'_>, holds: bool) -> bool {
        holds <==> {
            &&& stop.interrupt
            &&& receipt.fence > 0 && receipt.turn > 0 && receipt.generation > 0
            &&& receipt.turn == stop.turn
            &&& receipt.deadline matches Some(deadline) && deadline@ == stop.deadline@
            &&& receipt.op_key matches Some(key) && key@ == stop.op_key@
            &&& stop.dispatched_generation matches Some(generation) ==> generation == receipt.generation
        }
    }

    pub open spec fn outcome_presence_rule(completed: bool, stored: bool, readable: bool, result: OutcomePresence) -> bool {
        result == if completed {
            if readable { OutcomePresence::Read } else { OutcomePresence::Missing }
        } else {
            if stored { OutcomePresence::Unexpected } else { OutcomePresence::Without }
        }
    }

    pub open spec fn stop_outcome_rule(outcome: StopOutcome<'_>, stop: CompletedStop<'_>, holds: bool) -> bool {
        holds <==> {
            &&& outcome.op_key matches Some(key) && key@ == stop.op_key@
            &&& outcome.fence > 0
            &&& outcome.cutoff > stop.received_at
            &&& stop.dispatched_at matches Some(seen) ==> outcome.cutoff > seen
            &&& stop.observed_at matches Some(seen) ==> outcome.cutoff > seen
            &&& outcome.turn == stop.turn
            &&& outcome.generation == stop.generation
            &&& outcome.readable_time
        }
    }

    pub open spec fn requested_stop_rule(stop: StoredStop<'_>, operation: AgentOperation<'_>, requested: bool) -> bool {
        requested <==> {
            &&& stop.in_progress && !stop.settled && !stop.parked && !stop.rechecked
            &&& stop.own_response
            &&& stop.person matches Some(person) && person@ == operation.agent_owner@
            &&& stop.agent_created_at@ == operation.agent_created_at@
            &&& stop.command_id@ == operation.requested_id@
            &&& operation.interrupt && operation.confirmed
            &&& stop.sequence == operation.sequence
            &&& stop.fenced_at@ == operation.fenced_at@
            &&& stop.turn == operation.turn
            &&& stop.generation == operation.generation
            &&& stop.receipt_generation == operation.generation
        }
    }

    pub open spec fn stop_target_rule(target: StopTarget<'_>, current: CurrentTarget<'_>, state: TargetState) -> bool {
        let same_runtime = target.agent_created_at@ == current.agent_created_at@ && current.live && current.generation == Some(target.generation);
        state == if !same_runtime {
            TargetState::RuntimeReplaced
        } else if current.turn != Some(target.turn) {
            TargetState::TurnChanged
        } else {
            TargetState::Held
        }
    }

    pub open spec fn stop_response_rule(sent_to: Option<u64>, generation: u64, ended: bool, state: ResponseState) -> bool {
        state == if sent_to != Some(generation) {
            ResponseState::Corrupt
        } else if ended {
            ResponseState::Settled
        } else {
            ResponseState::Running
        }
    }
}
