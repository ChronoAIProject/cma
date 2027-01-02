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

}
