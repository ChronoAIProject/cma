verus! {

pub open spec fn queue_parent_rule(agent: AgentBinding<'_>, parent: Parent<'_>, result: ParentGate) -> bool {
    let bound = agent.sandbox@ == parent.sandbox@ && agent.owner@ == parent.owner@;
    match result {
        ParentGate::Missing => !bound,
        ParentGate::Inactive => bound && !(parent.status is Active),
        ParentGate::Current => bound && parent.status is Active,
    }
}

pub open spec fn queue_positions_rule(items: &[Item<'_>], sequence: u64, result: Positions) -> bool {
    &&& (result.first is Some ==> result.first->Some_0 < items@.len()
        && !(items@[result.first->Some_0 as int].state is Delivered))
    &&& (result.requested is Some ==> result.requested->Some_0 < items@.len()
        && items@[result.requested->Some_0 as int].sequence == sequence)
    &&& forall|i: int| 0 <= i < items@.len() && (result.first is None || i < result.first->Some_0) ==>
        (#[trigger] items@[i]).state is Delivered
    &&& forall|i: int| 0 <= i < items@.len() && (result.requested is None || i < result.requested->Some_0) ==>
        (#[trigger] items@[i]).sequence != sequence
}

pub open spec fn head_at(items: &[Item<'_>], index: int) -> bool {
    0 <= index < items@.len() && !(items@[index].state is Delivered)
        && forall|j: int| 0 <= j < index ==> (#[trigger] items@[j]).state is Delivered
}

pub open spec fn requested_at(items: &[Item<'_>], sequence: u64, index: int) -> bool {
    0 <= index < items@.len() && items@[index].sequence == sequence
        && forall|j: int| 0 <= j < index ==> (#[trigger] items@[j]).sequence != sequence
}

pub open spec fn queue_dispatch_rule(agent: Dispatch, items: &[Item<'_>], sequence: u64, result: DispatchPlan) -> bool {
    let ready = agent.status is Ready;
    let free = agent.active_turn is None && agent.settled && !agent.stop_requested
        && !(agent.delivery is Some && (agent.delivery->Some_0 is DispatchFenced || agent.delivery->Some_0 is RecoveryRequired));
    let empty = forall|i: int| 0 <= i < items@.len() ==> (#[trigger] items@[i]).state is Delivered;
    let eligible = |index: int| items@[index].sequence == sequence && items@[index].state is Queued;
    match result {
        DispatchPlan::Status => !ready,
        DispatchPlan::Conflict => ready && (!free || exists|i: int| #[trigger] head_at(items, i) && !eligible(i)),
        DispatchPlan::Absent => ready && free && empty,
        DispatchPlan::Fence(index) => ready && free && requested_at(items, sequence, index as int)
            && exists|i: int| #[trigger] head_at(items, i) && eligible(i),
    }
}

pub open spec fn queue_settlement_rule(
    items: &[Item<'_>], sequence: Option<u64>, send: WriteReply, result: QueueSettlement,
) -> bool {
    let exact = |i: int| sequence is Some && requested_at(items, sequence->Some_0, i);
    let fenced = |i: int| items@[i].state is DispatchFenced;
    let recoverable = |i: int| items@[i].state is RecoveryRequired;
    match result {
        QueueSettlement::Skip => sequence is None,
        QueueSettlement::Missing => sequence is Some && forall|i: int| 0 <= i < items@.len() ==>
            (#[trigger] items@[i]).sequence != sequence->Some_0,
        QueueSettlement::Replaced => sequence is Some && exists|i: int|
            #[trigger] requested_at(items, sequence->Some_0, i)
            && !fenced(i) && !(send is Confirmed && recoverable(i)),
        QueueSettlement::Deliver(index) => exact(index as int) && send is Confirmed
            && (fenced(index as int) || recoverable(index as int)),
        QueueSettlement::Retry(index) => exact(index as int) && send is Unwritten && fenced(index as int),
        QueueSettlement::Recover(index) => exact(index as int) && send is Ambiguous && fenced(index as int),
    }
}

pub open spec fn queue_sequences_rule(
    previous: u64,
    result: Result<(u64, u64), QueueSequenceError>,
) -> bool {
    match result {
        Ok((operation, turn)) => operation as int == previous as int + 1
            && turn as int == previous as int + 2,
        Err(QueueSequenceError::OperationOverflow) => previous == u64::MAX,
        Err(QueueSequenceError::TurnOverflow) => previous as int + 1 == u64::MAX as int,
    }
}

}
