verus! {

pub open spec fn runtime_activity_update_phase_rule(
    status: SandboxStatus, rollback: Option<bool>, phase: Option<OpExecPhase>,
) -> bool {
    let forward = status is Active && rollback == Some(false);
    let rollback_settled = (status is Active || status is Paused) && rollback == Some(true);
    &&& (forward ==> phase == Some(OpExecPhase::Executing))
    &&& (rollback_settled ==> phase == Some(OpExecPhase::FencingRollback))
    &&& (!forward && !rollback_settled ==> phase.is_none())
}

pub open spec fn runtime_activity_update_receipt_rule(
    phase: OpExecPhase, lease: &RuntimeActivityUpdateLease<'_>,
    receipt: &RuntimeActivityUpdateReceipt<'_>, settled: bool,
) -> bool {
    settled <==> {
        &&& receipt.committed_phase == Some(phase)
        &&& lease.phase == phase
        &&& receipt.terminal_fence == Some(lease.fence)
        &&& (receipt.target_originating_fence == Some(lease.originating_fence)
            && receipt.result_originating_fence == Some(lease.originating_fence))
        &&& (receipt.target_operation_id matches Some(id) && id@ == lease.operation_id@)
        &&& (receipt.target_image matches Some(target) && receipt.result_image matches Some(result)
            && target@ == result@)
    }
}

pub open spec fn runtime_activity_update_settlement_rule(
    status: SandboxStatus, rollback: Option<bool>, lease: &RuntimeActivityUpdateLease<'_>,
    receipt: &RuntimeActivityUpdateReceipt<'_>, settled: bool,
) -> bool {
    settled <==> (runtime_activity_update_phase_rule(status, rollback, Some(lease.phase))
        && runtime_activity_update_receipt_rule(lease.phase, lease, receipt, true))
}

}
