verus! {

pub open spec fn warm_schedule_rule(enabled: bool, warming: bool, every: u64, schedule: Option<WarmSchedule>) -> bool {
    &&& schedule.is_some() <==> enabled && warming
    &&& schedule matches Some(plan) ==> {
        &&& plan.interval_seconds == every
        &&& plan.deadline_seconds == 45
        &&& plan.lease_seconds == 70
        &&& plan.key@ == "view-warmer"@
        &&& plan.schema_version == 1
        &&& plan.initial_expiry == 0
        &&& plan.initial_holder@ == ""@
        &&& plan.holder_prefix@ == "usage-warmer-"@
    }
}

pub open spec fn warm_scope_plan_rule(
    principal: &str, admin: bool, sandbox_id: Option<&str>, plan: &WarmScopePlan<'_>,
) -> bool {
    &&& plan.principal@ == principal@
    &&& plan.admin == admin
    &&& plan.requested_id == sandbox_id
    &&& plan.canary.is_some() <==> sandbox_id.is_some()
    &&& plan.canary matches Some(check) ==> check.principal@ == principal@
        && !check.admin && Some(check.sandbox_id) == sandbox_id
}

pub open spec fn warm_success_rule<E, F>(observed: Result<Result<(), E>, F>, success: bool) -> bool {
    success <==> observed matches Ok(Ok(()))
}

}
