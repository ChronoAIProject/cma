#[test]
fn prewrite_rollback_boundaries() {
    use cma_conversation_service::operation_prewrite::rules::*;
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Working,
            Some(8),
            8,
            Rollback::<u8, u16>::NewTurn
        ),
        RollbackPlan::ClearTurn
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Working,
            Some(7),
            8,
            Rollback::<u8, u16>::NewTurn
        ),
        RollbackPlan::Keep
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Ready,
            Some(8),
            8,
            Rollback::<u8, u16>::Approval(19)
        ),
        RollbackPlan::Keep
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::WaitingApproval,
            Some(8),
            8,
            Rollback::<u8, u16>::Approval(19)
        ),
        RollbackPlan::NotifyApproval {
            snapshot: 19,
            change_status: false
        }
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Working,
            Some(8),
            8,
            Rollback::<u8, u16>::Approval(19)
        ),
        RollbackPlan::NotifyApproval {
            snapshot: 19,
            change_status: true
        }
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Working,
            Some(8),
            8,
            Rollback::<u8, u16>::WaitingApproval
        ),
        RollbackPlan::WaitForApproval
    ));
    assert!(matches!(
        prewrite_rollback(
            AgentStatus::Ready,
            None,
            8,
            Rollback::<u8, u16>::Settings(12)
        ),
        RollbackPlan::RestoreSettings(12)
    ));
}
