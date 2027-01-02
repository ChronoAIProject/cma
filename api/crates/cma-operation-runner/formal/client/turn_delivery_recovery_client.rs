use cma_operation_runner::fenced_timeout::turn_delivery_recovery::*;
use cma_operation_runner::fenced_timeout::turn_delivery_rules::TurnRuntimeWrite;
use cma_operation_runner::fenced_timeout::turn_rules::ApprovalRollback;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_turn_runtime_refusal() {
    let readback = turn_runtime_refusal(TurnRuntimeRefusal::BeforeFunding { funded: true });
    let plain = turn_runtime_refusal(TurnRuntimeRefusal::BeforeFunding { funded: false });
    let written = turn_runtime_refusal(TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Confirmed));
    let refused = turn_runtime_refusal(TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::AuthorityUnavailable));
    let unknown = turn_runtime_refusal(TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Ambiguous));
    let ghost exact = readback is ReadFunding && plain is PreWrite && written is Confirmed
        && refused is PreWrite && unknown is Ambiguous;
    assert(exact); // checks turn_runtime_refusal_result with turn_delivery_recovery_client::check_turn_runtime_refusal in fenced_timeout::turn_delivery_recovery::failed_runtime_lookup_recovers_only_funded_writes
}

pub fn check_turn_settlement_attempt(remaining: usize) {
    let first = turn_settlement_attempt(8);
    let last = turn_settlement_attempt(1);
    let exhausted = turn_settlement_attempt(0);
    let spent = turn_settlement_attempt(remaining);
    let ghost exact = first == Some(7) && last == Some(0) && exhausted is None
        && (spent is Some ==> spent->0 < remaining);
    assert(exact); // checks turn_settlement_attempt_result with turn_delivery_recovery_client::check_turn_settlement_attempt in fenced_timeout::turn_delivery_recovery::the_final_conflict_cannot_start_a_ninth_read
}

pub fn check_turn_pre_write_plan() {
    let same = turn_pre_write_plan(TurnRollbackKind::NewTurn, AgentStatus::Working, Some(7), 7, true);
    let replaced = turn_pre_write_plan(TurnRollbackKind::NewTurn, AgentStatus::Working, Some(8), 7, true);
    let waiting = turn_pre_write_plan(TurnRollbackKind::NewTurn, AgentStatus::WaitingApproval, Some(7), 7, false);
    let settings = turn_pre_write_plan(TurnRollbackKind::Settings, AgentStatus::Working, None, 7, false);
    let interrupted = turn_pre_write_plan(TurnRollbackKind::InterruptedApproval, AgentStatus::Working, Some(7), 7, false);
    let answer = turn_pre_write_plan(TurnRollbackKind::ApprovalAnswer, AgentStatus::WaitingApproval, Some(7), 7, false);
    let different = turn_pre_write_plan(TurnRollbackKind::ApprovalAnswer, AgentStatus::Working, Some(8), 7, false);
    let ghost exact = same == TurnRollbackPlan::FailTurn { source_deferred: true }
        && replaced is Keep && waiting is Keep && settings is RestoreSettings
        && interrupted matches TurnRollbackPlan::Approval(ApprovalRollback::RestoreStatus)
        && answer matches TurnRollbackPlan::Approval(ApprovalRollback::RestoreRequest)
        && different matches TurnRollbackPlan::Approval(ApprovalRollback::None);
    assert(exact); // checks turn_pre_write_plan_result with turn_delivery_recovery_client::check_turn_pre_write_plan in fenced_timeout::turn_delivery_recovery::pre_write_failure_cannot_roll_back_another_turn
}

} // verus!
