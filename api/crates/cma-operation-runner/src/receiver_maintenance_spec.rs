verus! {

pub open spec fn receiver_maintenance_plan_result(
    contains_failures: bool, result: ReceiverMaintenancePlan,
) -> bool {
    &&& (result is Contained <==> contains_failures)
    &&& (result matches ReceiverMaintenancePlan::Contained(step) ==>
        step == ReceiverMaintenanceStep::ServiceRetirements)
    &&& (result matches ReceiverMaintenancePlan::Legacy(steps) ==> steps@ == seq![
        ReceiverMaintenanceStep::PollAcquisitions,
        ReceiverMaintenanceStep::RetireInactive,
        ReceiverMaintenanceStep::RetryContained,
        ReceiverMaintenanceStep::ClearCompletedTimings,
        ReceiverMaintenanceStep::RecoverUnconfirmed,
        ReceiverMaintenanceStep::MaintainHandoffs,
    ])
}

}
