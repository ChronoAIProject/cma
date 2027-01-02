verus! {

pub open spec fn turn_runtime_refusal_result(
    observation: TurnRuntimeRefusal, step: TurnRuntimeRefusalStep,
) -> bool {
    let funded_refusal = observation == TurnRuntimeRefusal::BeforeFunding { funded: true };
    let proof_of_write = observation == TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Confirmed);
    let unknown_write = observation == TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Ambiguous);
    match step {
        TurnRuntimeRefusalStep::ReadFunding => funded_refusal,
        TurnRuntimeRefusalStep::Confirmed => proof_of_write,
        TurnRuntimeRefusalStep::Ambiguous => unknown_write,
        TurnRuntimeRefusalStep::PreWrite => !funded_refusal && !proof_of_write && !unknown_write,
    }
}

pub open spec fn turn_settlement_attempt_result(remaining: usize, next: Option<usize>) -> bool {
    match next {
        None => remaining == 0,
        Some(left) => left as int + 1 == remaining as int,
    }
}

pub open spec fn turn_pre_write_plan_result(
    kind: TurnRollbackKind, status: AgentStatus, active: Option<u64>, turn: u64, deferred: bool,
    plan: TurnRollbackPlan,
) -> bool {
    let same_turn = active == Some(turn);
    let working = status is Working;
    let awaiting_approval = status is WaitingApproval;
    let can_fail = kind is NewTurn && same_turn && working;
    let approval_case = kind is ApprovalAnswer || kind is InterruptedApproval;
    let restore_status = same_turn && working;
    let restore_request = same_turn && kind is ApprovalAnswer && (working || awaiting_approval);
    match plan {
        TurnRollbackPlan::Keep => !(kind is Settings) && !can_fail && !approval_case,
        TurnRollbackPlan::RestoreSettings => kind is Settings,
        TurnRollbackPlan::FailTurn { source_deferred } => can_fail && source_deferred == deferred,
        TurnRollbackPlan::Approval(approval) => approval_case
            && (restore_status <==> approval is RestoreStatus || approval is RestoreRequestAndStatus)
            && (restore_request <==> approval is RestoreRequest || approval is RestoreRequestAndStatus),
    }
}

} // verus!
