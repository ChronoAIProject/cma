use cma_operation_runner::receiver_maintenance::{
    receiver_maintenance_plan, ReceiverMaintenancePlan, ReceiverMaintenanceStep::*,
};

#[test]
fn receiver_maintenance_plan_uses_policy_and_preserves_order() {
    assert_eq!(
        receiver_maintenance_plan(true),
        ReceiverMaintenancePlan::Contained(ServiceRetirements)
    );
    assert_eq!(
        receiver_maintenance_plan(false),
        ReceiverMaintenancePlan::Legacy([
            PollAcquisitions,
            RetireInactive,
            RetryContained,
            ClearCompletedTimings,
            RecoverUnconfirmed,
            MaintainHandoffs,
        ])
    );
}
