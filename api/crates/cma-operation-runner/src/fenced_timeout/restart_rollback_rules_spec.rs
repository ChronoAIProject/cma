verus! {

pub open spec fn restart_rollback_step_rule<P, S>(
    facts: &RollbackFacts<'_, P, S>, step: RollbackStep<'_, P, S>,
) -> bool {
    let held = facts.fence == Some(RollbackFence::Current);
    let fenced = held && facts.owner_fenced;
    let current = fenced && (facts.current matches Some(answer) && answer);
    let stopped = current && facts.confirmed is Some;
    let lineage = stopped && facts.lineage_fenced;
    let prepared = lineage && facts.stopped is Some;
    let applied = prepared && (facts.written matches Some(answer) && answer);
    &&& (step is Fence <==> facts.fence is None)
    &&& (step is Stale <==> facts.fence == Some(RollbackFence::Stale))
    &&& (step is Superseded <==> facts.fence == Some(RollbackFence::Superseded)
        || fenced && (facts.current matches Some(answer) && !answer) || prepared && (facts.written matches Some(answer) && !answer))
    &&& (step is FenceOwner <==> held && !facts.owner_fenced)
    &&& (step is ReadAgent <==> fenced && facts.current is None)
    &&& (step is ConfirmStop <==> current && facts.confirmed is None)
    &&& (step is FenceParents <==> stopped && !facts.lineage_fenced)
    &&& (step is Prepare <==> lineage && facts.stopped is None)
    &&& (step is Write <==> prepared && facts.written is None)
    &&& (step is AppendEvent <==> applied && !facts.event_written)
    &&& (step is Settled <==> applied && facts.event_written)
    &&& (step matches RollbackStep::Prepare(receipt) ==> facts.confirmed == Some(receipt))
    &&& (step matches RollbackStep::Write(row) ==> facts.stopped == Some(row))
    &&& (step matches RollbackStep::Settled(row) ==> facts.stopped == Some(row))
}

pub open spec fn restart_reservation_rule(
    restart: bool, phase: RollbackPhase, cause: Option<RollbackCause>, plan: RollbackReservation,
) -> bool {
    let executing = restart && phase is Executing;
    let resume = restart && phase is FencingRollback && cause is None;
    &&& (plan is Deadline <==> executing && cause == Some(RollbackCause::Deadline))
    &&& (plan is Live <==> executing && cause == Some(RollbackCause::EffectRefused))
    &&& (plan is Resume <==> resume)
    &&& (plan is Refuse <==> !resume && !(executing && (cause == Some(RollbackCause::Deadline)
        || cause == Some(RollbackCause::EffectRefused))))
}

}
