verus! {

pub open spec fn stop_history_result(revision: u64, sequence: u64, result: StopHistory) -> bool {
    &&& (result is RevisionConflict <==> revision == u64::MAX)
    &&& (result is SequenceConflict <==> revision < u64::MAX && sequence == u64::MAX)
    &&& (result matches StopHistory::Stopped { revision: next, sequence: last } ==>
        next as int == revision as int + 1 && last as int == sequence as int + 1)
}

pub open spec fn stop_receipt_plan_result(
    reason: Option<StopReason>, conversation: Option<&str>, plan: StopReceiptPlan,
) -> bool {
    let supported = reason == Some(StopReason::Owner) || reason == Some(StopReason::BindingRetired);
    let retain = reason == Some(StopReason::Owner) && conversation is Some;
    &&& (plan is Refuse <==> !supported)
    &&& (plan is KeepOwnerAcknowledgement <==> retain)
    &&& (plan is RemoveOwnerAcknowledgement <==> supported && !retain)
}

pub open spec fn stop_slot_result(
    agent: &str, effect: &str, fence: u64, slot: &str, action: &str,
    authority: u64, live_processes: u32, result: bool,
) -> bool {
    result <==> (agent@, effect@, fence, 0u32) == (slot@, action@, authority, live_processes)
}

pub open spec fn stop_settlement_step_rule<Row>(facts: &StopSettlement<Row>, step: StopSettleStep) -> bool {
    let current = facts.fence == StopFence::Current;
    let parents = current && (facts.parents matches Some(answer) && answer);
    let matched = parents && (facts.guarded_row matches Some(Some(_)));
    let recorded = matched && facts.history == Some(StopPublication::Recorded);
    let fenced = recorded && facts.effect_fenced && facts.lineage_fenced;
    let remove = fenced && !facts.keep_receipt;
    let receipt = fenced && (facts.keep_receipt || facts.removed == Some(StopFence::Current));
    &&& (step is ReadParents <==> current && facts.parents is None)
    &&& (step is MatchRow <==> parents && facts.guarded_row is None)
    &&& (step is PublishHistory <==> matched && facts.history is None)
    &&& (step is FenceEffect <==> recorded && !facts.effect_fenced)
    &&& (step is FenceLineage <==> recorded && facts.effect_fenced && !facts.lineage_fenced)
    &&& (step is RemoveReceipt <==> remove && facts.removed is None)
    &&& (step is WriteCompanions <==> receipt && facts.companions is None)
    &&& (step is Stale <==> facts.fence == StopFence::Stale
        || remove && facts.removed == Some(StopFence::Stale)
        || receipt && facts.companions == Some(StopFence::Stale))
    &&& (step is Superseded <==> facts.fence == StopFence::Superseded
        || current && (facts.parents matches Some(answer) && !answer) || parents && facts.guarded_row == Some(None)
        || matched && facts.history == Some(StopPublication::Conflict)
        || remove && facts.removed == Some(StopFence::Superseded)
        || receipt && facts.companions == Some(StopFence::Superseded))
    &&& (step is SequenceConflict <==> matched && facts.history == Some(StopPublication::MissingHistory))
    &&& (step is Settled <==> receipt && facts.companions == Some(StopFence::Current))
}

pub open spec fn stop_memory_step_rule(facts: &MemoryStop, step: MemoryStopStep) -> bool {
    let reason_ready = (facts.owner matches Some(answer) && !answer) || (facts.owner matches Some(answer) && answer) && facts.owner_settled;
    let idle = reason_ready && (facts.idle matches Some(answer) && answer);
    let stopped = idle && facts.stopped;
    let needs_worktree = facts.worktree is Creating && !facts.worktree_failed;
    &&& (step is SettleOwner <==> (facts.owner matches Some(answer) && answer) && !facts.owner_settled)
    &&& (step is CheckIdle <==> reason_ready && facts.idle is None)
    &&& (step is StopAgent <==> idle && !facts.stopped)
    &&& (step is FailWorktree <==> stopped && needs_worktree)
    &&& (step is CheckProjection <==> stopped && !needs_worktree && !(facts.worktree is Other))
    &&& (step is Conflict <==> facts.owner is None || reason_ready && (facts.idle matches Some(answer) && !answer)
        || stopped && facts.worktree is Other)
}

pub open spec fn stop_companion_rule(creating: bool, failed: Option<bool>, step: StopCompanion) -> bool {
    &&& (step is FailWorktree <==> creating && failed is None)
    &&& (step is AppendEvent <==> !creating || (failed matches Some(answer) && answer))
    &&& (step is Superseded <==> creating && (failed matches Some(answer) && !answer))
}

#[verifier::prophetic]
pub open spec fn stop_readback_comparison<'a, T, A, F: FnOnce(&'a A, &'a A) -> bool>(
    time: Option<T>, expected: &'a A, observed: Option<Option<&'a A>>, same: F,
) -> bool {
    match (time, observed) {
        (Some(_), Some(Some(stored))) => {
            &&& same.requires((stored, expected))
            &&& forall |answer: bool| #[trigger] same.ensures((stored, expected), answer)
                ==> !same.ensures((stored, expected), !answer)
        },
        _ => time is None || observed is None || observed == Some(None),
    }
}

#[verifier::prophetic]
pub open spec fn stop_readback_rule<'a, T, A, F: FnOnce(&'a A, &'a A) -> bool>(
    time: Option<T>, expected: &'a A, observed: Option<Option<&'a A>>, same: F,
    step: StopReadback<T>,
) -> bool {
    match (time, observed) {
        (None, _) => step is Unconfirmed,
        (Some(at), None) => step == StopReadback::ReadAt(at),
        (Some(_), Some(None)) => step is Unconfirmed,
        (Some(_), Some(Some(stored))) => (
            exists |matched: bool| #[trigger] same.ensures((stored, expected), matched)
                && step == if matched { StopReadback::Applied } else { StopReadback::Unconfirmed }
        ),
    }
}

}
