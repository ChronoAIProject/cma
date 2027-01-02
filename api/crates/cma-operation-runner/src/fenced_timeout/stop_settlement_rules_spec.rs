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

pub open spec fn stop_settlement_step_rule(facts: &StopSettlement, step: StopSettleStep) -> bool {
    let current = facts.fence == StopFence::Current;
    let parents = current && facts.parents == Some(true);
    let matched = parents && facts.row_matched == Some(true);
    let recorded = matched && facts.history == Some(StopPublication::Recorded);
    let fenced = recorded && facts.effect_fenced && facts.lineage_fenced;
    let remove = fenced && !facts.keep_receipt;
    let receipt = fenced && (facts.keep_receipt || facts.removed == Some(StopFence::Current));
    &&& (step is ReadParents <==> current && facts.parents is None)
    &&& (step is MatchRow <==> parents && facts.row_matched is None)
    &&& (step is PublishHistory <==> matched && facts.history is None)
    &&& (step is FenceEffect <==> recorded && !facts.effect_fenced)
    &&& (step is FenceLineage <==> recorded && facts.effect_fenced && !facts.lineage_fenced)
    &&& (step is RemoveReceipt <==> remove && facts.removed is None)
    &&& (step is WriteCompanions <==> receipt && facts.companions is None)
    &&& (step is Stale <==> facts.fence == StopFence::Stale
        || remove && facts.removed == Some(StopFence::Stale)
        || receipt && facts.companions == Some(StopFence::Stale))
    &&& (step is Superseded <==> facts.fence == StopFence::Superseded
        || current && facts.parents == Some(false) || parents && facts.row_matched == Some(false)
        || matched && facts.history == Some(StopPublication::Conflict)
        || remove && facts.removed == Some(StopFence::Superseded)
        || receipt && facts.companions == Some(StopFence::Superseded))
    &&& (step is SequenceConflict <==> matched && facts.history == Some(StopPublication::MissingHistory))
    &&& (step is Settled <==> receipt && facts.companions == Some(StopFence::Current))
}

}
