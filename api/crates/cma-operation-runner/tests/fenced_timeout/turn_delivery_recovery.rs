use cma_operation_runner::fenced_timeout::turn_delivery_recovery::*;
use cma_operation_runner::fenced_timeout::turn_delivery_rules::TurnRuntimeWrite;
use cma_operation_runner::fenced_timeout::turn_rules::ApprovalRollback;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn failed_runtime_lookup_recovers_only_funded_writes() {
    assert_eq!(
        turn_runtime_refusal(TurnRuntimeRefusal::BeforeFunding { funded: false }),
        TurnRuntimeRefusalStep::PreWrite,
    );
    assert_eq!(
        turn_runtime_refusal(TurnRuntimeRefusal::BeforeFunding { funded: true }),
        TurnRuntimeRefusalStep::ReadFunding,
    );
    for (observed, expected) in [
        (
            TurnRuntimeWrite::Confirmed,
            TurnRuntimeRefusalStep::Confirmed,
        ),
        (
            TurnRuntimeWrite::Unsupported,
            TurnRuntimeRefusalStep::PreWrite,
        ),
        (
            TurnRuntimeWrite::AuthorityUnavailable,
            TurnRuntimeRefusalStep::PreWrite,
        ),
        (
            TurnRuntimeWrite::NotWritten,
            TurnRuntimeRefusalStep::PreWrite,
        ),
        (
            TurnRuntimeWrite::Ambiguous,
            TurnRuntimeRefusalStep::Ambiguous,
        ),
    ] {
        assert_eq!(
            turn_runtime_refusal(TurnRuntimeRefusal::FundedReadback(observed)),
            expected,
        );
    }
}

#[test]
fn the_final_conflict_cannot_start_a_ninth_read() {
    let mut remaining = 8;
    for expected in (0..8).rev() {
        let next = turn_settlement_attempt(remaining);
        assert_eq!(next, Some(expected));
        remaining = next.unwrap();
    }
    assert_eq!(turn_settlement_attempt(remaining), None);
    assert_eq!(turn_settlement_attempt(usize::MAX), Some(usize::MAX - 1));
}

#[test]
fn pre_write_failure_cannot_roll_back_another_turn() {
    use AgentStatus::{WaitingApproval, Working};
    use TurnRollbackKind::{ApprovalAnswer, InterruptedApproval, NewTurn, Settings};
    use TurnRollbackPlan::{Approval, FailTurn, Keep, RestoreSettings};

    assert_eq!(
        turn_pre_write_plan(Settings, Working, None, 7, false),
        RestoreSettings
    );
    assert_eq!(
        turn_pre_write_plan(NewTurn, Working, Some(7), 7, false),
        FailTurn {
            source_deferred: false
        }
    );
    assert_eq!(
        turn_pre_write_plan(NewTurn, Working, Some(7), 7, true),
        FailTurn {
            source_deferred: true
        }
    );
    assert_eq!(
        turn_pre_write_plan(NewTurn, Working, Some(8), 7, true),
        Keep
    );
    assert_eq!(
        turn_pre_write_plan(NewTurn, WaitingApproval, Some(7), 7, true),
        Keep
    );
    assert_eq!(
        turn_pre_write_plan(ApprovalAnswer, WaitingApproval, Some(7), 7, false),
        Approval(ApprovalRollback::RestoreRequest),
    );
    assert_eq!(
        turn_pre_write_plan(ApprovalAnswer, Working, Some(7), 7, false),
        Approval(ApprovalRollback::RestoreRequestAndStatus),
    );
    assert_eq!(
        turn_pre_write_plan(InterruptedApproval, Working, Some(7), 7, false),
        Approval(ApprovalRollback::RestoreStatus),
    );
    assert_eq!(
        turn_pre_write_plan(InterruptedApproval, Working, Some(8), 7, true),
        Approval(ApprovalRollback::None),
    );
}
