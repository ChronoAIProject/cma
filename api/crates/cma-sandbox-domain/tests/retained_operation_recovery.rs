use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationKind};
use cma_sandbox_domain::retained_operation_recovery::{
    retained_recovery, RecoveryAction, ReplayEvidence,
};

#[test]
fn retained_recovery_keeps_absolute_and_turn_actions_distinct() {
    use AgentOperationDelivery::*;
    use AgentOperationKind::*;
    use ReplayEvidence::*;
    for delivery in [DispatchFenced, RecoveryRequired] {
        for evidence in [Pending, ExactReceipt, ContextIdentityChanged] {
            for kind in [SendMessage, Steer, AnswerApproval] {
                assert!(matches!(
                    retained_recovery(kind, delivery, evidence),
                    RecoveryAction::ObserveTurn
                ));
            }
            assert!(matches!(
                retained_recovery(Interrupt, delivery, evidence),
                RecoveryAction::ObserveInterrupt
            ));
        }
        assert!(matches!(
            retained_recovery(UpdateSettings, delivery, Pending),
            RecoveryAction::ReplaySettings
        ));
        assert!(matches!(
            retained_recovery(UpdateSettings, delivery, ContextIdentityChanged),
            RecoveryAction::ReplaySettings
        ));
        assert!(matches!(
            retained_recovery(UpdateSettings, delivery, ExactReceipt),
            RecoveryAction::ConfirmSettings
        ));
        assert!(matches!(
            retained_recovery(RefreshContext, delivery, Pending),
            RecoveryAction::ReplayContext
        ));
        assert!(matches!(
            retained_recovery(RefreshContext, delivery, ExactReceipt),
            RecoveryAction::ConfirmContext
        ));
        assert!(matches!(
            retained_recovery(RefreshContext, delivery, ContextIdentityChanged),
            RecoveryAction::RetireContext
        ));
    }
    for delivery in [
        WriteConfirmed,
        ExecutionObserved,
        PreWriteFailed,
        RuntimeLost,
    ] {
        for kind in [
            SendMessage,
            Steer,
            Interrupt,
            AnswerApproval,
            UpdateSettings,
            RefreshContext,
        ] {
            for evidence in [Pending, ExactReceipt, ContextIdentityChanged] {
                assert!(matches!(
                    retained_recovery(kind, delivery, evidence),
                    RecoveryAction::None
                ));
            }
        }
    }
}
