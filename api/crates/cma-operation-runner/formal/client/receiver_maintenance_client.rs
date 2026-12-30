use cma_operation_runner::receiver_maintenance::*;

verus! {

pub fn check_receiver_maintenance_plan(contains_failures: bool) {
    use ReceiverMaintenanceStep::*;

    let legacy = receiver_maintenance_plan(false);
    assert(legacy matches ReceiverMaintenancePlan::Legacy(steps) && steps@[2] == RetryContained && steps@[3] == ClearCompletedTimings); // checks receiver_maintenance_plan_result with check_receiver_maintenance_plan in receiver_maintenance::receiver_maintenance_plan_uses_policy_and_preserves_order
    assert(legacy matches ReceiverMaintenancePlan::Legacy(steps)
        && steps@[0] == PollAcquisitions && steps@[1] == RetireInactive
        && steps@[4] == RecoverUnconfirmed && steps@[5] == MaintainHandoffs);
    let contained = receiver_maintenance_plan(true);
    assert(contained == ReceiverMaintenancePlan::Contained(ServiceRetirements));
    let selected = receiver_maintenance_plan(contains_failures);
    assert(selected is Contained <==> contains_failures);
    assert(selected is Legacy <==> !contains_failures);
}

}
